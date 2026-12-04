//! Strict reading plus the FMS profile checks that need the source document.
//!
//! cim-kit rejects incomplete, malformed or namespace-ill-formed XML, and in
//! single-description mode a second description of an object or a repeated property.
//! The profile pass checks only what is particular to the radial extract: the header,
//! object identity and the class and property allow-list.
use super::{ImportError, MAX_LINES, MAX_XML_BYTES, Position};
use cim_kit::{Dataset, Error, Mrid, ReadOptions, Rule, Value, cgmes3::SCHEMA, cgmes3::attributes as attr, header::MD_NS, line_and_column, reader::read_into};
use roxmltree::{Document, Node, ParsingOptions};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const CIM: &str = "http://iec.ch/TC57/CIM100#";

/// What one kind of source document may hold.
pub(super) struct Profile {
    uri: &'static str,
    /// Whether the header may name the models this one depends on.
    dependent: bool,
    classes: &'static [&'static str],
    properties: &'static [&'static str],
    references: &'static [&'static str],
    /// The finding code for a wrong header.
    code: &'static str,
}

/// The equipment of one radial feeder.
pub(super) const EQ: Profile = Profile {
    uri: "http://iec.ch/TC57/ns/CIM/CoreEquipment-EU/3.0",
    dependent: false,
    classes: &["PowerTransformer", "ConnectivityNode", "Terminal", "ACLineSegment"],
    properties: &[
        "IdentifiedObject.mRID",
        "IdentifiedObject.name",
        "IdentifiedObject.description",
        "ACLineSegment.r",
        "Terminal.ConductingEquipment",
        "Terminal.ConnectivityNode",
        "Terminal.phases",
        "ACDCTerminal.sequenceNumber",
    ],
    references: &["Terminal.ConductingEquipment", "Terminal.ConnectivityNode", "Terminal.phases"],
    code: "model-profile",
};

/// Where that equipment lies.
pub(super) const GL: Profile = Profile {
    uri: "http://iec.ch/TC57/ns/CIM/GeographicalLocation-EU/3.0",
    dependent: true,
    classes: &["Location", "PositionPoint", "CoordinateSystem"],
    properties: &[
        "IdentifiedObject.mRID",
        "IdentifiedObject.name",
        "IdentifiedObject.description",
        "Location.PowerSystemResources",
        "Location.CoordinateSystem",
        "CoordinateSystem.crsUrn",
        "PositionPoint.Location",
        "PositionPoint.sequenceNumber",
        "PositionPoint.xPosition",
        "PositionPoint.yPosition",
    ],
    references: &["Location.PowerSystemResources", "Location.CoordinateSystem", "PositionPoint.Location"],
    code: "locations-profile",
};

/// Read the feeder's equipment document.
pub(super) fn read(xml: &[u8]) -> Result<Dataset, ImportError> {
    let mut dataset = Dataset::new(SCHEMA);
    read_into_profile(&mut dataset, xml, &EQ)?;
    Ok(dataset)
}

/// Read the equipment's geography into the dataset that holds the equipment.
pub(super) fn read_locations(dataset: &mut Dataset, xml: &[u8]) -> Result<(), ImportError> {
    read_into_profile(dataset, xml, &GL)
}

fn read_into_profile(dataset: &mut Dataset, xml: &[u8], profile: &Profile) -> Result<(), ImportError> {
    if xml.len() > MAX_XML_BYTES {
        return Err(ImportError::new("model-size", None, "export a single feeder extract of at most 8 MiB"));
    }
    let text = std::str::from_utf8(xml).map_err(|_| ImportError::new("xml", None, "supply a UTF-8 XML document"))?;
    let at = |offset: Option<u64>| offset.map(|o| line_and_column(text, o)).map(|(line, column)| Position { line, column });
    let options = ReadOptions::strict().with_single_description(true).with_max_diagnostics(16).with_max_input_bytes(MAX_XML_BYTES as u64);
    let read = read_into(dataset, xml, None, &options);
    // A cut-off transfer is the one reader error worth reporting before the profile:
    // the remedy is to fetch the file again, not to correct the export.
    if let Err(Error::Truncated { open, position, .. }) = &read {
        let open = open.as_deref().unwrap_or("markup");
        return Err(ImportError::new("truncated", None, format!("the model ends inside {open}; transfer or export it again")).at(at(Some(*position))));
    }
    check_structure(text, profile)?;
    let read = read.map_err(|e| {
        let position = at(e.position());
        match e {
            Error::Xml { message, .. } | Error::NotCimXml { message, .. } => ImportError::new("xml", None, message),
            other => ImportError::new("cim-reader", None, other.to_string()),
        }
        .at(position)
    })?;
    if let Some(d) = read.report.iter().next() {
        let code = match d.rule {
            Rule::ConflictingValue | Rule::CardinalityExceeded => "duplicate-property",
            Rule::DuplicateMrid => "duplicate-mrid",
            rule => rule.code(),
        };
        return Err(ImportError::new(code, d.object.as_ref().map(Mrid::canonical).as_deref(), d.message.clone()).at(at(d.position)));
    }
    let Some(header) = read.header else { return Err(profile.error()) };
    if header.profiles != [profile.uri] || (!profile.dependent && !header.dependent_on.is_empty()) || !header.id.is_some_and(|id| id.is_uuid()) {
        return Err(profile.error());
    }
    for (_, object) in dataset.iter() {
        if let Some(mrid) = object.get(attr::identified_object::mRID).and_then(Value::as_str)
            && Mrid::parse(mrid) != *object.mrid()
        {
            return Err(ImportError::new("object-mrid", Some(&object.mrid().canonical()), "make the literal mRID agree with the RDF identity"));
        }
    }
    Ok(())
}

impl Profile {
    fn error(&self) -> ImportError {
        let scope = if self.dependent { "" } else { "self-contained " };
        ImportError::new(self.code, None, format!("supply a single {scope}md:FullModel with a UUID and exactly one {} profile", self.uri))
    }
}

fn check_structure(text: &str, profile: &Profile) -> Result<(), ImportError> {
    let options = ParsingOptions { allow_dtd: false, nodes_limit: 65_536, ..Default::default() };
    let doc = Document::parse_with_options(text, options).map_err(|e| {
        let pos = e.pos();
        ImportError::new("xml", None, e.to_string()).at(Some(Position { line: pos.row.into(), column: pos.col.into() }))
    })?;
    let at = |node: Node<'_, '_>| {
        let pos = doc.text_pos_at(node.range().start);
        Some(Position { line: pos.row.into(), column: pos.col.into() })
    };
    let root = doc.root_element();
    if !root.has_tag_name((RDF, "RDF")) || root.attributes().len() != 0 {
        return Err(ImportError::new("xml", None, "use rdf:RDF as the document root and absolute model identities").at(at(root)));
    }
    for node in root.descendants().filter(Node::is_element) {
        if node.children().any(|child| child.is_element()) && node.children().any(|c| c.is_text() && c.text().is_some_and(|s| !s.trim().is_empty())) {
            return Err(ImportError::new("xml", None, "remove mixed element and text content from the model").at(at(node)));
        }
    }
    let mut objects = root.children().filter(Node::is_element);
    let Some(header) = objects.next() else { return Err(profile.error()) };
    if !header.has_tag_name((MD_NS, "FullModel")) || header.attribute((RDF, "about")).is_none() || header.attributes().len() != 1 {
        return Err(profile.error().at(at(header)));
    }
    for prop in header.children().filter(Node::is_element) {
        if (!profile.dependent && prop.has_tag_name((MD_NS, "Model.DependentOn")))
            || prop.children().any(|c| c.is_element())
            || prop.attributes().any(|a| a.namespace() != Some(RDF) || a.name() != "resource")
        {
            return Err(profile.error().at(at(prop)));
        }
    }
    let mut line_count = 0;
    for object in objects {
        let tag = object.tag_name();
        let id = object.attribute((RDF, "ID")).or_else(|| object.attribute((RDF, "about"))).map(Mrid::parse);
        let identity = id.as_ref().map(Mrid::canonical);
        if tag.namespace() != Some(CIM) || !profile.classes.contains(&tag.name()) {
            let message = if profile.dependent {
                format!("{} is outside the feeder's geography; export only Location, PositionPoint and CoordinateSystem", tag.name())
            } else {
                format!("{} falls outside the four-class radial extract; review its connectivity before preparing the extract", tag.name())
            };
            return Err(ImportError::new("unsupported-class", identity.as_deref(), message).at(at(object)));
        }
        if !id.is_some_and(|mrid| mrid.is_uuid()) || object.attributes().len() != 1 {
            return Err(ImportError::new("object-mrid", identity.as_deref(), "supply exactly one rdf:ID or rdf:about with the source UUID").at(at(object)));
        }
        if object.children().any(|c| c.is_text() && c.text().is_some_and(|s| !s.trim().is_empty())) {
            return Err(ImportError::new("property-value", identity.as_deref(), "put equipment values inside their CIM property elements").at(at(object)));
        }
        if tag.name() == "ACLineSegment" {
            line_count += 1;
            if line_count > MAX_LINES {
                return Err(ImportError::new("line-count", identity.as_deref(), "export at most 256 line sections per feeder").at(at(object)));
            }
        }
        check_properties(object, identity.as_deref(), profile, at)?;
    }
    Ok(())
}

fn check_properties<'a, 'i>(
    object: Node<'a, 'i>,
    id: Option<&str>,
    profile: &Profile,
    at: impl Fn(Node<'a, 'i>) -> Option<Position>,
) -> Result<(), ImportError> {
    for prop in object.children().filter(Node::is_element) {
        let name = prop.tag_name().name();
        if prop.tag_name().namespace() != Some(CIM) || !profile.properties.contains(&name) {
            return Err(ImportError::new("unsupported-property", id, format!("{name} is outside the feeder extract; review it before projecting this asset"))
                .at(at(prop)));
        }
        let reference = profile.references.contains(&name);
        let valid_attributes =
            if reference { prop.attributes().len() == 1 && prop.attribute((RDF, "resource")).is_some() } else { prop.attributes().len() == 0 };
        if !valid_attributes || prop.children().any(|c| c.is_element() || (reference && c.is_text() && c.text().is_some_and(|s| !s.trim().is_empty()))) {
            return Err(ImportError::new("property-value", id, format!("use the expected literal or rdf:resource form for {name}")).at(at(prop)));
        }
    }
    Ok(())
}
