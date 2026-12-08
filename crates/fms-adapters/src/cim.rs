//! Offline projection of one operator-selected CGMES 3.0 Equipment extract.
mod document;

use cim_kit::{
    Dataset, Mrid, Object, Value,
    cgmes3::{SCHEMA, attributes as attr, classes},
};
use fms_core::grid::{GridSpec, Line, Transformer};
use fms_core::model::NodeId;
use fms_core::units::Kw;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

/// FMS application profile for a single balanced radial feeder.
pub const PROFILE: &str = "cgmes3-eq-radial-v1";
/// Maximum size of one uncompressed UTF-8 model.
pub const MAX_XML_BYTES: usize = 8 * 1024 * 1024;
/// Maximum number of line sections accepted by the feeder desk.
pub const MAX_LINES: usize = 256;

/// Commissioned engineering inputs absent from the supported equipment extract.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bindings {
    /// Canonical equipment UUID of the one transformer.
    pub transformer_mrid: String,
    /// Canonical connectivity node UUID of the LV terminal.
    pub root_node_mrid: String,
    /// Balanced line-to-line nominal voltage, in kV.
    pub nominal_kv: f64,
    /// Approved active-power limits for the transformer and every line section.
    pub ratings_kw: Vec<EquipmentRating>,
}

/// Approved power limit keyed by the source equipment identity.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquipmentRating {
    /// Canonical equipment UUID.
    pub equipment_mrid: String,
    /// Limit in kW, positive and finite.
    pub kw: f64,
}

/// A reviewed projection for the existing grid export and operator desk.
#[derive(Debug)]
pub struct ImportedGrid {
    /// Checked, radially oriented topology using source UUIDs.
    pub grid: GridSpec,
    /// Source display names for imported assets and nodes that have a name.
    pub asset_names: BTreeMap<String, String>,
    /// WGS 84 `[longitude, latitude]` per asset when geography was supplied: one point for the
    /// transformer, a route from the supplying node to the far node for each line section.
    pub locations: BTreeMap<String, Vec<[f64; 2]>>,
}

/// The one coordinate reference system accepted: WGS 84, longitude then latitude.
pub const WGS84: &str = "urn:ogc:def:crs:EPSG::4326";
/// Most points on one line section's route.
pub const MAX_ROUTE_POINTS: usize = 256;

/// An actionable refusal. No partial grid is returned.
#[derive(Debug, Serialize)]
pub struct ImportError {
    /// Stable reason for automation.
    pub code: &'static str,
    /// Source equipment, node or terminal identity when known.
    pub object: Option<String>,
    /// Correction for the model or its bindings.
    pub message: String,
    /// Where in the model document the finding starts, when it comes from the document.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
}

/// A one-based line and column in the submitted model document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Position {
    /// One-based line number.
    pub line: u64,
    /// One-based column, counted in characters.
    pub column: u64,
}

impl ImportError {
    fn new(code: &'static str, object: Option<&str>, message: impl Into<String>) -> Self {
        Self { code, object: object.map(str::to_owned), message: message.into(), position: None }
    }

    fn at(mut self, position: Option<Position>) -> Self {
        self.position = position;
        self
    }
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code)?;
        if let Some(Position { line, column }) = self.position {
            write!(f, " at {line}:{column}")?;
        }
        if let Some(object) = &self.object {
            write!(f, " ({object})")?;
        }
        write!(f, ": {}", self.message)
    }
}

impl std::error::Error for ImportError {}

/// Import one Equipment FullModel and its explicit operator bindings.
///
/// The root terminal determines orientation. Ratings and resistance are never inferred.
/// An unsupported class, unresolved equipment connection or unusable branch rejects the
/// entire projection.
///
/// # Errors
/// Returns a coded finding if the extract or the bindings do not satisfy [`PROFILE`].
///
/// `locations`, when given, is the feeder's CGMES 3.0 GeographicalLocation-EU document. It
/// must place the transformer and every line section, or the import is refused.
pub fn import_grid(xml: &[u8], locations: Option<&[u8]>, bindings: &Bindings) -> Result<ImportedGrid, ImportError> {
    let mut dataset = document::read(xml)?;
    let mut ratings = bindings.ratings()?;
    let mut transformers = dataset.iter_exact(classes::PowerTransformer).map(|(_, t)| t.mrid().canonical());
    let Some(transformer) = transformers.next() else {
        return Err(ImportError::new("transformer", None, "include the feeder's one PowerTransformer"));
    };
    if transformers.next().is_some() || transformer != bindings.transformer_mrid {
        return Err(ImportError::new(
            "transformer",
            Some(&bindings.transformer_mrid),
            "select one transformer by its canonical equipment UUID and export only that feeder",
        ));
    }
    drop(transformers);
    let count = dataset.count_class(classes::ACLineSegment);
    if !(1..=MAX_LINES).contains(&count) {
        return Err(ImportError::new("line-count", None, format!("supply between 1 and {MAX_LINES} line sections in one feeder")));
    }
    let mut terminals = terminal_nodes(&dataset)?;
    let root = bindings.root_node_mrid.as_str();
    let [end_a, end_b] = endpoints(&mut terminals, &bindings.transformer_mrid)?;
    let upstream = if end_a == root {
        end_b
    } else if end_b == root {
        end_a
    } else {
        return Err(ImportError::new("root-node", Some(root), "select the connectivity node of the transformer's LV terminal"));
    };
    let transformer =
        Transformer { id: bindings.transformer_mrid.clone(), node: NodeId::from(root), rating: take_rating(&mut ratings, &bindings.transformer_mrid)? };
    let mut lines = Vec::with_capacity(count);
    for (_, object) in dataset.iter_exact(classes::ACLineSegment) {
        let id = object.mrid().canonical();
        let [from, to] = endpoints(&mut terminals, &id)?;
        if from == upstream || to == upstream {
            return Err(ImportError::new(
                "upstream-branch",
                Some(&id),
                "exclude sections connected to the transformer's upstream terminal or correct the selected LV root",
            ));
        }
        let r_ohm = object
            .get(attr::ac_line_segment::r)
            .and_then(Value::as_f64)
            .filter(|r| r.is_finite() && *r >= 0.0)
            .ok_or_else(|| ImportError::new("line-resistance", Some(&id), "supply a finite, non-negative ACLineSegment.r in ohms for the whole section"))?;
        // The reactance only informs the simulator's AC truth; a section without one gets 0.
        let x_ohm = object.get(attr::ac_line_segment::x).and_then(Value::as_f64).filter(|x| x.is_finite() && *x >= 0.0).unwrap_or(0.0);
        lines.push(Line { rating: take_rating(&mut ratings, &id)?, id, from: NodeId(from), to: NodeId(to), r_ohm, x_ohm });
    }
    if let Some((id, _)) = ratings.first_key_value() {
        return Err(ImportError::new("unknown-rating", Some(id), "remove the rating for equipment outside this feeder"));
    }
    let nodes = orient(&mut lines, root)?;
    let mut asset_names = BTreeMap::new();
    for (_, object) in dataset.iter() {
        let id = object.mrid().canonical();
        if object.class() == classes::Terminal || id == upstream {
            continue;
        }
        if object.class() == classes::ConnectivityNode && !nodes.contains(&id) {
            return Err(ImportError::new("unused-node", Some(&id), "remove the isolated node or connect it to the feeder"));
        }
        if let Some(name) = object.get(attr::identified_object::name).and_then(Value::as_str) {
            let trimmed = name.trim();
            if trimmed.is_empty() || name.chars().any(char::is_control) || trimmed.chars().count() > 256 {
                return Err(ImportError::new("asset-name", Some(&id), "supply a printable display name of 1–256 characters or omit IdentifiedObject.name"));
            }
            asset_names.insert(id, trimmed.to_owned());
        }
    }
    let grid = GridSpec { v_nom_kv: bindings.nominal_kv, transformer, lines };
    let locations = match locations {
        Some(gl) => {
            document::read_locations(&mut dataset, gl)?;
            place(&dataset, &grid)?
        }
        None => BTreeMap::new(),
    };
    Ok(ImportedGrid { grid, asset_names, locations })
}

/// Project the GL objects onto the grid's assets, every asset placed, routes oriented.
fn place(dataset: &Dataset, grid: &GridSpec) -> Result<BTreeMap<String, Vec<[f64; 2]>>, ImportError> {
    let mut points = BTreeMap::<String, Vec<(Option<i64>, [f64; 2])>>::new();
    for (_, point) in dataset.iter_exact(classes::PositionPoint) {
        let id = point.mrid().canonical();
        let location = point
            .get(attr::position_point::Location)
            .and_then(Value::as_reference)
            .ok_or_else(|| ImportError::new("location-points", Some(&id), "give every PositionPoint its Location"))?;
        let coordinate = |attr, low: f64, high: f64, axis: &str| {
            point
                .get(attr)
                .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
                .filter(|v: &f64| v.is_finite() && (low..=high).contains(v))
                .map(|v| (v * 1e6).round() / 1e6)
                .ok_or_else(|| ImportError::new("location-coordinate", Some(&id), format!("supply a finite {axis} between {low} and {high} degrees")))
        };
        let x = coordinate(attr::position_point::xPosition, -180.0, 180.0, "xPosition (longitude)")?;
        let y = coordinate(attr::position_point::yPosition, -90.0, 90.0, "yPosition (latitude)")?;
        let sequence = point.get(attr::position_point::sequenceNumber).and_then(Value::as_i64);
        points.entry(location.canonical()).or_default().push((sequence, [x, y]));
    }
    let assets: BTreeSet<&str> = std::iter::once(grid.transformer.id.as_str()).chain(grid.lines.iter().map(|l| l.id.as_str())).collect();
    let mut routes = BTreeMap::<String, Vec<[f64; 2]>>::new();
    for (_, location) in dataset.iter_exact(classes::Location) {
        let id = location.mrid().canonical();
        let crs = dataset
            .follow(location, attr::location::CoordinateSystem)
            .and_then(|crs| crs.get(attr::coordinate_system::crsUrn))
            .and_then(Value::as_str)
            .map(str::trim);
        if crs != Some(WGS84) {
            return Err(ImportError::new("location-crs", Some(&id), format!("give the Location a CoordinateSystem with crsUrn {WGS84}")));
        }
        let mut equipment = location.get_all(attr::location::PowerSystemResources).iter().filter_map(|slot| slot.value.as_reference());
        let (Some(asset), None) = (equipment.next().map(Mrid::canonical), equipment.next()) else {
            return Err(ImportError::new("location-equipment", Some(&id), "name exactly one PowerSystemResource per Location"));
        };
        if !assets.contains(asset.as_str()) {
            return Err(ImportError::new("location-equipment", Some(&id), "place only the feeder's transformer and line sections"));
        }
        let mut route = points.remove(&id).unwrap_or_default();
        if route.len() > 1 && (route.iter().any(|(s, _)| s.is_none()) || route.iter().map(|(s, _)| *s).collect::<BTreeSet<_>>().len() != route.len()) {
            return Err(ImportError::new("location-sequence", Some(&id), "give each PositionPoint of the Location its own sequenceNumber"));
        }
        route.sort_by_key(|(s, _)| *s);
        let expected = if asset == grid.transformer.id { 1..=1 } else { 2..=MAX_ROUTE_POINTS };
        if !expected.contains(&route.len()) {
            let want = if asset == grid.transformer.id {
                "exactly one PositionPoint for the transformer".to_owned()
            } else {
                format!("2 to {MAX_ROUTE_POINTS} PositionPoints along the line section")
            };
            return Err(ImportError::new("location-points", Some(&asset), format!("supply {want}")));
        }
        if routes.insert(asset.clone(), route.into_iter().map(|(_, p)| p).collect()).is_some() {
            return Err(ImportError::new("location-equipment", Some(&asset), "give each asset one Location"));
        }
    }
    if let Some((location, _)) = points.first_key_value() {
        return Err(ImportError::new("location-points", Some(location), "every PositionPoint must belong to a Location in this document"));
    }
    if let Some(missing) = assets.iter().find(|a| !routes.contains_key(**a)) {
        return Err(ImportError::new("location-missing", Some(missing), "place the transformer and every line section, or omit the locations"));
    }
    orient_routes(&mut routes, grid);
    Ok(routes)
}

/// Turn each route to run from its supplying node, walking out from the transformer.
fn orient_routes(routes: &mut BTreeMap<String, Vec<[f64; 2]>>, grid: &GridSpec) {
    let distance = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let Some(&station) = routes.get(&grid.transformer.id).and_then(|points| points.first()) else { return };
    let mut frontier = VecDeque::from([(grid.transformer.node.0.as_str(), station)]);
    while let Some((node, from)) = frontier.pop_front() {
        for line in grid.lines.iter().filter(|l| l.from.0 == node) {
            let Some(route) = routes.get_mut(&line.id) else { continue };
            if let (Some(&first), Some(&last)) = (route.first(), route.last())
                && distance(last, from) < distance(first, from)
            {
                route.reverse();
            }
            if let Some(&end) = route.last() {
                frontier.push_back((line.to.0.as_str(), end));
            }
        }
    }
}

impl Bindings {
    fn ratings(&self) -> Result<BTreeMap<&str, Kw>, ImportError> {
        for id in [&self.transformer_mrid, &self.root_node_mrid] {
            canonical_id(id)?;
        }
        if !self.nominal_kv.is_finite() || self.nominal_kv <= 0.0 || self.nominal_kv > 1.0 {
            return Err(ImportError::new("nominal-voltage", None, "supply the approved LV line-to-line voltage in kV, greater than zero and at most 1"));
        }
        let mut ratings = BTreeMap::new();
        for entry in &self.ratings_kw {
            let id = entry.equipment_mrid.as_str();
            canonical_id(id)?;
            if !entry.kw.is_finite() || entry.kw <= 0.0 || ratings.insert(id, Kw(entry.kw)).is_some() {
                return Err(ImportError::new("invalid-rating", Some(id), "supply exactly one positive finite kW rating for each equipment UUID"));
            }
        }
        Ok(ratings)
    }
}

fn canonical_id(id: &str) -> Result<(), ImportError> {
    let mrid = Mrid::parse(id);
    if !mrid.is_uuid() || mrid.canonical() != id {
        return Err(ImportError::new("binding-mrid", Some(id), "use the lower-case, hyphenated source UUID without an RDF prefix"));
    }
    Ok(())
}

fn take_rating(ratings: &mut BTreeMap<&str, Kw>, id: &str) -> Result<Kw, ImportError> {
    ratings.remove(id).ok_or_else(|| ImportError::new("missing-rating", Some(id), "add this equipment's approved active-power limit to ratings_kw"))
}

fn terminal_nodes(dataset: &Dataset) -> Result<BTreeMap<String, Vec<String>>, ImportError> {
    let mut terminals: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (_, terminal) in dataset.iter_exact(classes::Terminal) {
        let id = terminal.mrid().canonical();
        let reference = |attr, message| -> Result<&Object, ImportError> {
            dataset.follow(terminal, attr).ok_or_else(|| ImportError::new("terminal-reference", Some(&id), message))
        };
        let equipment = reference(attr::terminal::ConductingEquipment, "supply Terminal.ConductingEquipment pointing to a model asset")?;
        let node = reference(attr::terminal::ConnectivityNode, "supply Terminal.ConnectivityNode pointing to a model node")?;
        if !matches!(equipment.class(), classes::PowerTransformer | classes::ACLineSegment) || node.class() != classes::ConnectivityNode {
            return Err(ImportError::new("terminal-reference", Some(&id), "connect the terminal to one supported equipment and one ConnectivityNode"));
        }
        if let Some(value) = terminal.get(attr::terminal::phases)
            && !value.as_enum().is_some_and(|v| matches!(SCHEMA.enum_value(v).label, "ABC" | "ABCN"))
        {
            return Err(ImportError::new("terminal-phases", Some(&id), "select balanced three-phase terminals (ABC or ABCN)"));
        }
        terminals.entry(equipment.mrid().canonical()).or_default().push(node.mrid().canonical());
    }
    Ok(terminals)
}

fn endpoints(terminals: &mut BTreeMap<String, Vec<String>>, id: &str) -> Result<[String; 2], ImportError> {
    let nodes = terminals.remove(id).unwrap_or_default();
    let pair: [String; 2] =
        nodes.try_into().map_err(|_| ImportError::new("terminal-count", Some(id), "supply two terminals on distinct connectivity nodes"))?;
    let [from, to] = &pair;
    if from == to {
        return Err(ImportError::new("self-loop", Some(id), "the two terminals must connect to different nodes"));
    }
    Ok(pair)
}

/// Traverse by adjacency without relying on terminal order or equipment orientation.
fn orient(lines: &mut [Line], root: &str) -> Result<BTreeSet<String>, ImportError> {
    lines.sort_by(|a, b| a.id.cmp(&b.id));
    let mut adjacency = BTreeMap::<String, Vec<usize>>::new();
    for (index, line) in lines.iter().enumerate() {
        adjacency.entry(line.from.0.clone()).or_default().push(index);
        adjacency.entry(line.to.0.clone()).or_default().push(index);
    }
    let mut nodes = BTreeSet::from([root.to_owned()]);
    let mut frontier = VecDeque::from([root.to_owned()]);
    let mut visited = BTreeSet::new();
    while let Some(node) = frontier.pop_front() {
        for index in adjacency.get(&node).into_iter().flatten() {
            if !visited.insert(*index) {
                continue;
            }
            let Some(line) = lines.get_mut(*index) else { continue };
            if line.to.0 == node {
                std::mem::swap(&mut line.from, &mut line.to);
            }
            if !nodes.insert(line.to.0.clone()) {
                return Err(ImportError::new("cycle", Some(&line.id), "select a radial feeder and resolve the loop or parallel path"));
            }
            frontier.push_back(line.to.0.clone());
        }
    }
    if let Some((_, line)) = lines.iter().enumerate().find(|(index, _)| !visited.contains(index)) {
        return Err(ImportError::new("disconnected", Some(&line.id), "connect the line to the selected LV root or export it in a different feeder"));
    }
    Ok(nodes)
}
