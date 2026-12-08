//! Regression coverage for the offline feeder projection.
#![cfg(feature = "cim")]

use fms_adapters::cim::{Bindings, MAX_XML_BYTES, import_grid};
use fms_core::grid::Topology;
use serde::Deserialize;

const XML: &str = include_str!("../fixtures/cim/feeder.xml");
const ROOT: &str = "f3e5e407-da87-429a-b673-000000000002";
const LINE: &str = "f3e5e407-da87-429a-b673-000000000006";
const RESISTANCE: &str = "<cim:ACLineSegment.r>0.04</cim:ACLineSegment.r>";
const NODE_4: &str = "<cim:ConnectivityNode rdf:ID=\"_f3e5e407-da87-429a-b673-000000000004\">";
const SCOPED: &str = "<cim:ConnectivityNode xmlns:t=\"http://iec.ch/TC57/CIM100#\"";

fn bindings() -> std::result::Result<Bindings, serde_json::Error> {
    #[derive(Deserialize)]
    struct Example {
        grid: Bindings,
    }
    serde_json::from_str::<Example>(include_str!("../fixtures/cim/bindings.json")).map(|example| example.grid)
}

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn refuses(xml: &str, bindings: &Bindings, expected: &str) -> Result {
    let error = import_grid(xml.as_bytes(), None, bindings).err().ok_or("unexpectedly accepted the input")?;
    assert_eq!(error.code, expected, "{error}");
    Ok(())
}

#[test]
fn projection_preserves_ids_names_and_units_independent_of_input_order() -> Result {
    let mut bindings = bindings()?;
    let imported = import_grid(XML.as_bytes(), None, &bindings)?;
    assert_eq!(imported.grid.transformer.node.0, ROOT);
    assert_eq!(imported.grid.transformer.rating.0, 250.);
    assert_eq!(imported.asset_names.len(), 6);
    assert_eq!(imported.asset_names.get(ROOT).map(String::as_str), Some("Elm LV bus"));
    assert_eq!(imported.asset_names.get(LINE).map(String::as_str), Some("Orchard cable"));
    let first = imported.grid.lines.first().ok_or("missing line")?;
    assert_eq!(first.id, LINE);
    assert_eq!(first.from.0, ROOT);
    assert_eq!(first.rating.0, 90.);
    assert_eq!(first.r_ohm, 0.04);
    assert_eq!(Topology::new(imported.grid.clone())?.nodes().count(), 3);
    let doc = roxmltree::Document::parse(XML)?;
    let mut children = doc.root_element().children().filter(roxmltree::Node::is_element);
    let header = children.next().ok_or("missing header")?;
    let mut reordered = XML.get(..header.range().end).ok_or("missing header range")?.to_owned();
    for object in children.rev() {
        reordered.push_str(XML.get(object.range()).ok_or("missing object range")?);
    }
    reordered.push_str("</rdf:RDF>");
    bindings.ratings_kw.reverse();
    let reversed = import_grid(reordered.as_bytes(), None, &bindings)?;
    assert_eq!(imported.grid, reversed.grid);
    assert_eq!(imported.asset_names, reversed.asset_names);
    Ok(())
}

#[test]
fn rejects_partial_or_lossy_xml_before_projecting_it() -> Result {
    let bindings = bindings()?;
    let comment = XML.replace("<rdf:RDF ", "<!-- An XML declaration example: <!DOCTYPE RDF> -->\n<rdf:RDF ");
    import_grid(comment.as_bytes(), None, &bindings)?;
    let bad = [
        (XML.replace("</rdf:RDF>", ""), "truncated"),
        (XML.get(..XML.len() / 2).unwrap_or_default().to_owned(), "truncated"),
        (XML.replace("</rdf:RDF>", "</rdf:wrong>"), "xml"),
        (XML.replace("<rdf:RDF ", "<!DOCTYPE RDF [<!ENTITY label 'Elm'>]><rdf:RDF "), "xml"),
        (XML.replace("Equipment-EU/3.0", "Equipment-EU/2.4"), "model-profile"),
        (
            XML.replace("</md:FullModel>", "<md:Model.DependentOn rdf:resource=\"urn:uuid:f3e5e407-da87-429a-b673-000000000001\"/></md:FullModel>"),
            "model-profile",
        ),
        (XML.replace("ACLineSegment rdf:ID", "Breaker rdf:ID"), "xml"),
        (XML.replace("ACLineSegment", "Breaker"), "unsupported-class"),
        (XML.replace("ACLineSegment.r>", "ACLineSegment.x>"), "unsupported-property"),
        (XML.replace("0.04</cim:ACLineSegment.r>", "0.04</cim:ACLineSegment.r><cim:ACLineSegment.r>999</cim:ACLineSegment.r>"), "duplicate-property"),
        (XML.replace("ConnectivityNode rdf:ID", "ConnectivityNode xml:base=\"https://example.org/\" rdf:ID"), "object-mrid"),
        (XML.replace("Elm LV bus", "Elm\nLV bus"), "asset-name"),
        (XML.replace("Elm LV bus", &"a".repeat(257)), "asset-name"),
        (XML.replace("Elm LV bus", "   "), "asset-name"),
    ];
    for (xml, expected) in bad {
        refuses(&xml, &bindings, expected)?;
    }
    let twice = "<cim:Terminal.ConnectivityNode rdf:resource=\"#_f3e5e407-da87-429a-b673-000000000004\"/></cim:Terminal>";
    let (head, tail) = XML.split_once("</cim:Terminal>").ok_or("fixture missing terminal")?;
    refuses(&format!("{head}{twice}{tail}"), &bindings, "duplicate-property")?;
    let too_big = vec![b' '; MAX_XML_BYTES + 1];
    let error = import_grid(&too_big, None, &bindings).err().ok_or("overlong model accepted")?;
    assert_eq!(error.code, "model-size");
    Ok(())
}

#[test]
fn a_scoped_prefix_is_read_in_scope_and_a_second_description_is_refused() -> Result {
    let bindings = bindings()?;
    let scoped = XML.replace("<cim:PowerTransformer ", &format!("{} ", SCOPED.replace("ConnectivityNode", "PowerTransformer"))).replace(
        "<cim:IdentifiedObject.name>Elm transformer</cim:IdentifiedObject.name>",
        "<t:IdentifiedObject.name>Elm transformer</t:IdentifiedObject.name>",
    );
    import_grid(scoped.as_bytes(), None, &bindings)?;
    let unbound = XML.replace(NODE_4, &NODE_4.replace("<cim:ConnectivityNode", SCOPED)).replace("cim:PowerTransformer", "t:PowerTransformer");
    let error = import_grid(unbound.as_bytes(), None, &bindings).err().ok_or("unbound prefix accepted")?;
    assert!(error.code == "xml" && error.to_string().contains("prefix"), "{error}");
    let about = format!("<cim:ACLineSegment rdf:about=\"#_{LINE}\">\n    <cim:ACLineSegment.r>2</cim:ACLineSegment.r>\n  </cim:ACLineSegment>\n  </rdf:RDF>");
    let twice = XML.replace("</rdf:RDF>", &about);
    let error = import_grid(twice.as_bytes(), None, &bindings).err().ok_or("second description accepted")?;
    assert_eq!(error.code, "duplicate-mrid", "{error}");
    assert_eq!(error.object.as_deref(), Some(LINE));
    let line = twice.lines().position(|l| l.contains("rdf:about=\"#_")).map(|i| i as u64 + 1);
    assert_eq!(error.position.map(|p| p.line), line, "{error}");
    Ok(())
}

#[test]
fn document_findings_name_their_line_and_column() -> Result {
    let bindings = bindings()?;
    let line_in = |xml: &str, needle: &str| xml.lines().position(|l| l.contains(needle)).map(|i| i as u64 + 1);
    let line_of = |needle: &str| line_in(XML, needle);
    let cut = XML.replace("</rdf:RDF>", "");
    let truncated = import_grid(cut.as_bytes(), None, &bindings).err().ok_or("truncated model accepted")?;
    assert_eq!(truncated.position.map(|p| p.line), line_of("<rdf:RDF "), "{truncated}");
    let repeated = XML.replace(RESISTANCE, &format!("{RESISTANCE}<cim:ACLineSegment.r>9</cim:ACLineSegment.r>"));
    let duplicate = import_grid(repeated.as_bytes(), None, &bindings).err().ok_or("repeated r accepted")?;
    assert_eq!(duplicate.code, "duplicate-property");
    assert_eq!(duplicate.object.as_deref(), Some(LINE));
    assert_eq!(duplicate.position.map(|p| p.line), line_of(RESISTANCE), "{duplicate}");
    let breaker = XML.replace("ACLineSegment", "Breaker");
    let class = import_grid(breaker.as_bytes(), None, &bindings).err().ok_or("breaker accepted")?;
    let at = class.position.ok_or("class finding without position")?;
    assert_eq!(Some(at.line), line_in(&breaker, "<cim:Breaker "));
    assert!(class.to_string().starts_with(&format!("unsupported-class at {}:{}", at.line, at.column)), "{class}");
    Ok(())
}

#[test]
fn flags_bad_topology_with_equipment_identity() -> Result {
    let bindings = bindings()?;
    let node_ref = |suffix| format!("Terminal.ConnectivityNode rdf:resource=\"#_f3e5e407-da87-429a-b673-0000000000{suffix}\"");
    let bad = [
        (XML.replace(&node_ref("04"), &node_ref("03")), "cycle"),
        (XML.replace(&node_ref("04"), &node_ref("01")), "upstream-branch"),
        (XML.replace(&node_ref("04"), &node_ref("02")), "self-loop"),
        (XML.replace(&node_ref("04"), &node_ref("99")), "terminal-reference"),
        (XML.replace(&node_ref("04"), &node_ref("07")), "terminal-reference"),
        (XML.replace("</rdf:RDF>", "<cim:ConnectivityNode rdf:ID=\"_f3e5e407-da87-429a-b673-000000000099\"/></rdf:RDF>"), "unused-node"),
        (XML.replace(RESISTANCE, ""), "line-resistance"),
        (XML.replace("0.04</cim:", "-1</cim:"), "line-resistance"),
        (XML.replace("0.04</cim:", "INF</cim:"), "line-resistance"),
        (XML.replace("000000000012\"", "000000000011\""), "duplicate-mrid"),
        (XML.replace("</cim:Terminal>", "<cim:Terminal.phases rdf:resource=\"http://iec.ch/TC57/CIM100#PhaseCode.A\"/></cim:Terminal>"), "terminal-phases"),
        (XML.replace(RESISTANCE, "<cim:IdentifiedObject.mRID>wrong</cim:IdentifiedObject.mRID>"), "object-mrid"),
    ];
    for (xml, expected) in bad {
        refuses(&xml, &bindings, expected)?;
    }
    let error = import_grid(XML.replace(RESISTANCE, "").as_bytes(), None, &bindings).err().ok_or("missing r accepted")?;
    assert_eq!(error.object.as_deref(), Some(LINE));
    Ok(())
}

#[test]
fn requires_explicit_unambiguous_ratings_and_root() -> Result {
    let mut b = bindings()?;
    b.root_node_mrid = LINE.to_owned();
    refuses(XML, &b, "root-node")?;
    b.root_node_mrid = ROOT.to_owned();
    b.transformer_mrid.make_ascii_uppercase();
    refuses(XML, &b, "binding-mrid")?;
    b.transformer_mrid.make_ascii_lowercase();
    for kv in [0., 20., f64::NAN] {
        b.nominal_kv = kv;
        refuses(XML, &b, "nominal-voltage")?;
    }
    b.nominal_kv = 0.4;
    let mut last = b.ratings_kw.pop().ok_or("missing rating")?;
    refuses(XML, &b, "missing-rating")?;
    last.kw = -40.;
    b.ratings_kw.push(last);
    refuses(XML, &b, "invalid-rating")?;
    let entry = b.ratings_kw.last_mut().ok_or("missing rating")?;
    entry.kw = 100.;
    entry.equipment_mrid = LINE.to_owned();
    refuses(XML, &b, "invalid-rating")?;
    Ok(())
}

#[test]
fn requires_every_branch_to_reach_the_selected_root() -> Result {
    let bindings = bindings()?;
    let (start, tail) = XML.rsplit_once("<cim:Terminal ").ok_or("fixture missing last terminal")?;
    let (terminal, end) = tail.split_once("</cim:Terminal>").ok_or("unterminated fixture")?;
    refuses(&format!("{start}{end}"), &bindings, "terminal-count")?;
    let isolated = "f3e5e407-da87-429a-b673-000000000019";
    let (before, last_root_link) = start.rsplit_once(ROOT).ok_or("fixture missing root branch")?;
    let new_node = format!("<cim:ConnectivityNode rdf:ID=\"_{isolated}\"/>");
    let disconnected = format!("{before}{isolated}{last_root_link}<cim:Terminal {terminal}</cim:Terminal>{new_node}{end}");
    refuses(&disconnected, &bindings, "disconnected")
}

#[test]
fn accepts_the_full_feeder_bound_and_refuses_the_next_section() -> Result {
    use fms_adapters::cim::{EquipmentRating, MAX_LINES};
    use std::fmt::Write;
    use uuid::Uuid;

    let mut bindings = bindings()?;
    let mut xml = XML.trim_end().strip_suffix("</rdf:RDF>").ok_or("missing RDF closing tag")?.to_owned();
    for index in 2..MAX_LINES {
        let key = index as u128 * 4;
        let line = Uuid::from_u128(key);
        let node = Uuid::from_u128(key + 1);
        write!(
            xml,
            r#"<cim:ACLineSegment rdf:ID="_{line}"><cim:ACLineSegment.r>0.01</cim:ACLineSegment.r></cim:ACLineSegment><cim:ConnectivityNode rdf:ID="_{node}"/>"#
        )?;
        for (terminal, connected) in [(Uuid::from_u128(key + 2), node.to_string()), (Uuid::from_u128(key + 3), ROOT.to_owned())] {
            write!(
                xml,
                r##"<cim:Terminal rdf:ID="_{terminal}"><cim:Terminal.ConductingEquipment rdf:resource="#_{line}"/><cim:Terminal.ConnectivityNode rdf:resource="#_{connected}"/></cim:Terminal>"##
            )?;
        }
        bindings.ratings_kw.push(EquipmentRating { equipment_mrid: line.to_string(), kw: 50. });
    }
    let bounded = format!("{xml}</rdf:RDF>");
    let imported = import_grid(bounded.as_bytes(), None, &bindings)?;
    assert_eq!(imported.grid.lines.len(), MAX_LINES);
    assert_eq!(Topology::new(imported.grid)?.nodes().count(), MAX_LINES + 1);
    xml.push_str("<cim:ACLineSegment rdf:ID=\"_f3e5e407-da87-429a-b673-000000000099\"/></rdf:RDF>");
    refuses(&xml, &bindings, "line-count")
}

const GL: &str = include_str!("../fixtures/cim/locations.xml");
const TRANSFORMER: &str = "f3e5e407-da87-429a-b673-000000000005";
const MILL: &str = "f3e5e407-da87-429a-b673-000000000007";

fn refuses_locations(gl: &str, expected: &str) -> Result {
    let error = import_grid(XML.as_bytes(), Some(gl.as_bytes()), &bindings()?).err().ok_or("unexpectedly accepted the locations")?;
    assert_eq!(error.code, expected, "{error}");
    Ok(())
}

#[test]
fn locations_place_every_asset_with_routes_from_the_supplying_end() -> Result {
    let imported = import_grid(XML.as_bytes(), Some(GL.as_bytes()), &bindings()?)?;
    assert_eq!(imported.locations.len(), 3);
    let station = [9.9312, 53.5518];
    let route = |id: &str| imported.locations.get(id).cloned().unwrap_or_default();
    assert_eq!(route(TRANSFORMER), [station]);
    // The Orchard route is written from its far end; it is turned to start at the bus.
    assert_eq!(route(LINE).first(), Some(&station));
    assert_eq!(route(LINE).last(), Some(&[9.9349, 53.5539]));
    assert_eq!(route(MILL).first(), Some(&station));
    // Without locations nothing changes.
    assert!(import_grid(XML.as_bytes(), None, &bindings()?)?.locations.is_empty());
    Ok(())
}

#[test]
fn locations_that_cannot_be_drawn_are_refused() -> Result {
    refuses_locations(&GL.replace("GeographicalLocation-EU", "CoreEquipment-EU"), "locations-profile")?;
    refuses_locations(&GL.replace("EPSG::4326", "EPSG::25832"), "location-crs")?;
    refuses_locations(&GL.replacen("53.551800", "91.000000", 1), "location-coordinate")?;
    refuses_locations(&GL.replacen("9.931200", "east", 1), "location-coordinate")?;
    refuses_locations(&GL.replace("#_f3e5e407-da87-429a-b673-000000000005\"", "#_f3e5e407-da87-429a-b673-000000000003\""), "location-equipment")?;
    // Mill cable's Location removed, with its points.
    let without_mill = GL.split("  <cim:Location rdf:ID=\"_f3e5e407-da87-429a-b673-000000000130\">").next().ok_or("fixture")?.to_owned() + "</rdf:RDF>\n";
    refuses_locations(&without_mill, "location-missing")?;
    // A line with one point left.
    let one_point = GL.split("  <cim:PositionPoint rdf:ID=\"_f3e5e407-da87-429a-b673-000000000132\">").next().ok_or("fixture")?.to_owned() + "</rdf:RDF>\n";
    refuses_locations(&one_point, "location-points")?;
    refuses_locations(&GL.replacen("<cim:PositionPoint.sequenceNumber>2<", "<cim:PositionPoint.sequenceNumber>1<", 1), "location-sequence")?;
    refuses_locations(
        &GL.replacen("<cim:IdentifiedObject.name>WGS 84", "<cim:Location.mainAddress>x</cim:Location.mainAddress><cim:IdentifiedObject.name>WGS 84", 1),
        "unsupported-property",
    )?;
    refuses_locations(
        &GL.replacen("<cim:CoordinateSystem ", "<cim:StreetAddress ", 1).replacen("</cim:CoordinateSystem>", "</cim:StreetAddress>", 1),
        "unsupported-class",
    )?;
    refuses_locations(&GL.replacen("<?xml version=\"1.0\" encoding=\"UTF-8\"?>", "<?xml version=\"1.0\"?><!DOCTYPE r [<!ENTITY a \"b\">]>", 1), "xml")?;
    Ok(())
}
