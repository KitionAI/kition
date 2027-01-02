// Copied from kition-sdk crates/kition-office-core/src/ops.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Typed operations on drawing objects (`KitDrawing 1.0` section 3), parsed and validated from
//! `drawing.*` command parameters and applied to a [`DrawingObject`]. A kit runs one operation
//! inside one of its own commands, so the edit is one transaction in its undo history and KDM
//! KDM state; nothing here keeps a history.

use serde_json::{Value, json};

use crate::geom::Xfrm;
use crate::model::{self, DrawingObject, Fill, Geometry, ObjectKind, Placement, Stroke, TextBody};

/// Largest frame side or offset a command may set, points (about 55 m).
pub const MAX_LENGTH: f64 = 158_400.0;
/// Most objects one command may name.
pub const MAX_IDS: usize = 10_000;

/// A command's structured failure (DR11).
#[derive(Clone, Debug, PartialEq)]
pub struct DrawingError {
    /// `invalid`, `not-found`, `unsupported`, or `read-only`.
    pub code: &'static str,
    pub message: String,
    /// The property an `unsupported` error is about.
    pub property: Option<String>,
}

impl DrawingError {
    pub fn invalid(message: impl Into<String>) -> Self {
        DrawingError { code: "invalid", message: message.into(), property: None }
    }
    /// Commands address the slide, page or sheet being edited (DR9); an id on another part
    /// requires navigating to that part first.
    pub fn not_found(id: &str) -> Self {
        DrawingError {
            code: "not-found",
            message: format!(
                "no drawing object `{id}` on the slide, page or sheet being edited; to reach another, go to it first (the run tool's `target`); drawing.describe without `ids` lists the objects here"
            ),
            property: None,
        }
    }
    pub fn unsupported(property: &str, message: impl Into<String>) -> Self {
        DrawingError { code: "unsupported", message: message.into(), property: Some(property.into()) }
    }
    pub fn read_only() -> Self {
        DrawingError { code: "read-only", message: "the document is read-only for this person".into(), property: None }
    }
    /// The error as command results report it: `{code, message, data: {property}}`.
    pub fn to_value(&self) -> Value {
        let mut v = json!({ "code": self.code, "message": self.message });
        if let Some(p) = &self.property {
            v["data"] = json!({ "property": p });
        }
        v
    }
}

impl std::fmt::Display for DrawingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for DrawingError {}

pub type Result<T> = std::result::Result<T, DrawingError>;

/// How a transform changes each object's frame.
#[derive(Clone, Debug, PartialEq)]
pub enum FrameChange {
    /// Set the whole frame (one object), or each object's (a gesture's commit).
    Set(Vec<(String, Xfrm)>),
    /// Move, turn, or mirror every named object by the same amounts.
    By { ids: Vec<String>, dx: f64, dy: f64, rotate_by: f64, flip_h: bool, flip_v: bool },
    /// `drawing.transform`'s `frame` in part: set the members of one object's frame it gives
    /// (`{width, height}` resizes it in place); the others keep their values.
    Members(String, FrameMembers),
}

/// The members of a frame a `drawing.transform` gives: each given one set, each left out kept.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameMembers {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub rotation: Option<f64>,
    pub flip_h: Option<bool>,
    pub flip_v: Option<bool>,
}

impl FrameMembers {
    /// `frame` with these members set, checked.
    pub fn applied(&self, frame: &Xfrm) -> Result<Xfrm> {
        let mut f = *frame;
        f.x = self.x.unwrap_or(f.x);
        f.y = self.y.unwrap_or(f.y);
        f.width = self.width.unwrap_or(f.width);
        f.height = self.height.unwrap_or(f.height);
        f.rotation = self.rotation.map_or(f.rotation, |r| r.rem_euclid(360.0));
        f.flip_h = self.flip_h.unwrap_or(f.flip_h);
        f.flip_v = self.flip_v.unwrap_or(f.flip_v);
        check_frame(&f)?;
        Ok(f)
    }
}

/// Formatting changes; `None` leaves a property as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Format {
    pub fill: Option<Fill>,
    pub stroke: Option<Stroke>,
    pub geometry: Option<Geometry>,
    /// The shadow and glow to set (`Some(None)`: none); a member left out stays (DR24).
    pub shadow: Option<Option<crate::model::Shadow>>,
    pub glow: Option<Option<crate::model::Glow>>,
    /// Soft edges and the reflection to set (`Some(None)`: none).
    pub soft_edge: Option<Option<f64>>,
    pub reflection: Option<Option<crate::stored::Reflection>>,
    /// How the frame is kept, as `drawing.insert` takes it (DR5).
    pub placement: Option<Placement>,
    /// A picture's alternative text (`picture.description`; `Some(None)`: none).
    pub description: Option<Option<String>>,
}

/// One operation. A chart change is the largest; an operation is parsed once per command, so its
/// size does not matter.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum DrawingOp {
    Insert(Box<DrawingObject>),
    Delete(Vec<String>),
    Transform(FrameChange),
    Format {
        ids: Vec<String>,
        format: Format,
    },
    /// New text. Without `layout` only the paragraphs change and the body keeps its anchor,
    /// insets, wrap, and autofit; without `paragraphs` they stay too. `warp` sets the body's text
    /// warp (`Some(None)` removes it, DR27).
    Text {
        /// The objects whose text changes, each the same way.
        ids: Vec<String>,
        /// A table's cell whose text changes ([`CELL_TEXT_MEMBERS`]): its paragraphs, its margins
        /// (`insets`), its vertical alignment and text direction; `None`: the object's own text.
        cell: Option<crate::table::CellAt>,
        body: TextBody,
        layout: bool,
        paragraphs: bool,
        warp: Option<Option<model::Warp>>,
    },
    /// `drawing.text` with `cells`: the words of a whole table, a row of texts for each of its rows
    /// as `drawing.describe` gives them. Every cell keeps its look; none is added or removed.
    Cells {
        id: String,
        cells: Vec<Vec<String>>,
    },
    /// `drawing.reconnect` (`KitDrawing` 1.4, DR25): one end of connector `id` glued to `to`, or
    /// left free (moved to `point` when given).
    Reconnect {
        id: String,
        end: usize,
        to: Option<crate::connect::End>,
        point: Option<crate::Point>,
    },
    /// `drawing.chart` (`KitDrawing` 1.1, DR16).
    Chart {
        /// The charts the change applies to, each the same way.
        ids: Vec<String>,
        change: crate::chart::ChartChange,
    },
}

impl DrawingOp {
    /// The objects the operation changes (none for an insert).
    pub fn ids(&self) -> Vec<String> {
        match self {
            DrawingOp::Insert(_) => Vec::new(),
            DrawingOp::Delete(ids) | DrawingOp::Format { ids, .. } => ids.clone(),
            DrawingOp::Transform(FrameChange::Set(frames)) => frames.iter().map(|(id, _)| id.clone()).collect(),
            DrawingOp::Transform(FrameChange::By { ids, .. }) => ids.clone(),
            DrawingOp::Transform(FrameChange::Members(id, _)) => vec![id.clone()],
            DrawingOp::Text { ids, .. } | DrawingOp::Chart { ids, .. } => ids.clone(),
            DrawingOp::Reconnect { id, .. } | DrawingOp::Cells { id, .. } => vec![id.clone()],
        }
    }

    /// Parses `drawing.<name>` parameters. `drawing.describe` is a query, not an operation.
    pub fn parse(command: &str, p: &Value) -> Result<DrawingOp> {
        match command {
            "drawing.insert" => Ok(DrawingOp::Insert(Box::new(insert(p)?))),
            "drawing.delete" => Ok(DrawingOp::Delete(ids(p)?)),
            "drawing.transform" => transform(p),
            "drawing.format" => Ok(DrawingOp::Format { ids: ids(p)?, format: format(p)? }),
            "drawing.text" => {
                let ids = ids(p)?;
                no_paragraphs("drawing.text", p)?;
                if let Some(cells) = p.get("cells") {
                    return table_text(ids, cells, p);
                }
                let cell = cell_text(p)?;
                let warp = warp(p)?;
                let paragraphs = text_has_paragraphs(p);
                let layout = text_lays_out(p);
                let body = match (paragraphs, layout) {
                    (true, _) => text(p)?,
                    (false, true) => layout_only(p)?,
                    (false, false) if warp.is_some() => TextBody::default(),
                    (false, false) => return Err(DrawingError::invalid("give `text` or `warp`")),
                };
                Ok(DrawingOp::Text { ids, cell, body, layout, paragraphs, warp })
            }
            "drawing.reconnect" => {
                let [id] = <[String; 1]>::try_from(ids(p)?)
                    .map_err(|_| DrawingError::invalid("`drawing.reconnect` changes one connector: `ids` names one"))?;
                let id: &str = &id;
                let end = match p.get("end").and_then(Value::as_str) {
                    Some("start") => 0,
                    Some("end") => 1,
                    _ => return Err(DrawingError::invalid("`end` is `start` or `end`")),
                };
                let to = match p.get("to") {
                    None | Some(Value::Null) => None,
                    Some(t) => {
                        let to = t
                            .as_str()
                            .map(str::to_string)
                            .or_else(|| t.as_u64().map(|n| n.to_string()))
                            .ok_or_else(|| DrawingError::invalid("`to` names an object"))?;
                        let site =
                            p.get("site").and_then(Value::as_u64).ok_or_else(|| DrawingError::invalid("`site` is the site's index on `to`"))?;
                        if to == id {
                            return Err(DrawingError::invalid("a connector does not glue to itself"));
                        }
                        Some(crate::connect::End { id: to, site: site as usize })
                    }
                };
                let point = match p.get("point") {
                    None | Some(Value::Null) => None,
                    Some(v) => {
                        let xy: [f64; 2] = serde_json::from_value(v.clone()).map_err(|_| DrawingError::invalid("`point` is [x, y]"))?;
                        if !xy.iter().all(|c| c.is_finite() && c.abs() <= 1e7) {
                            return Err(DrawingError::invalid("`point` is [x, y]"));
                        }
                        Some(crate::Point::new(xy[0], xy[1]))
                    }
                };
                Ok(DrawingOp::Reconnect { id: id.into(), end, to, point })
            }
            "drawing.chart" => Ok(DrawingOp::Chart { ids: ids(p)?, change: crate::chart::ChartChange::parse(p)? }),
            other => Err(DrawingError::invalid(format!("`{other}` is not a drawing operation"))),
        }
    }

    /// Applies the operation to object `o` (one the operation names). Inserts and deletes are
    /// the kit's to apply to its own list; for them this does nothing.
    pub fn apply(&self, o: &mut DrawingObject) -> Result<()> {
        match self {
            DrawingOp::Insert(_) | DrawingOp::Delete(_) => Ok(()),
            DrawingOp::Transform(FrameChange::Set(frames)) => {
                if let Some((_, f)) = frames.iter().find(|(id, _)| *id == o.id) {
                    o.frame = *f;
                }
                Ok(())
            }
            DrawingOp::Transform(FrameChange::By { dx, dy, rotate_by, flip_h, flip_v, .. }) => {
                o.frame = moved(&o.frame, *dx, *dy, *rotate_by, *flip_h, *flip_v)?;
                Ok(())
            }
            DrawingOp::Transform(FrameChange::Members(id, members)) => {
                if *id == o.id {
                    o.frame = members.applied(&o.frame)?;
                }
                Ok(())
            }
            DrawingOp::Format { format, .. } => {
                if let Some(fill) = &format.fill {
                    o.fill = Some(fill.clone());
                }
                if let Some(stroke) = &format.stroke {
                    o.stroke = Some(merge_stroke(o.stroke.take(), stroke));
                }
                if let Some(g) = &format.geometry {
                    o.geometry = g.clone();
                }
                if let Some(placement) = &format.placement {
                    o.placement = placement.clone();
                }
                if let Some(description) = &format.description {
                    let Some(picture) = o.picture.as_mut() else {
                        // Every kit has its own command for the alternative text of the objects
                        // it holds, under its own id, so the refusal says how to find it.
                        let kind = serde_json::to_value(o.kind).unwrap_or_default();
                        return Err(DrawingError::unsupported(
                            "picture",
                            format!(
                                "object {} is no picture (its kind is `{}`): `picture.description` is a picture's alternative text only. To set another object's, search the commands for `alternative text`",
                                o.id,
                                kind.as_str().unwrap_or_default()
                            ),
                        ));
                    };
                    picture.description.clone_from(description);
                }
                if format.shadow.is_some() || format.glow.is_some() || format.soft_edge.is_some() || format.reflection.is_some() {
                    let mut e = o.effects.take().unwrap_or_default();
                    if let Some(sh) = &format.shadow {
                        e.shadow.clone_from(sh);
                    }
                    if let Some(gl) = &format.glow {
                        e.glow.clone_from(gl);
                    }
                    if let Some(soft) = format.soft_edge {
                        e.soft_edge = soft;
                    }
                    if let Some(r) = &format.reflection {
                        e.reflection.clone_from(r);
                    }
                    o.effects = (!e.is_empty()).then_some(e);
                }
                Ok(())
            }
            DrawingOp::Text { cell: Some(at), body, paragraphs, .. } => {
                let (id, is_table) = (o.id.clone(), o.kind == ObjectKind::Table);
                let Some(table) = o.table.as_mut().filter(|_| is_table) else {
                    return Err(DrawingError::unsupported("cell", format!("object {id} is not a table: `cell` names a table's cell")));
                };
                let (rows, columns) = table.size();
                let Some(text) = table.cells.get_mut(at.row).and_then(|row| row.get_mut(at.column)) else {
                    return Err(DrawingError::invalid(format!(
                        "`cell` names {{row: {}, column: {}}}, and table {id} has {rows} rows and {columns} columns (counted from 0)",
                        at.row, at.column
                    )));
                };
                // The shared table holds a cell's plain text; a kit keeps its runs, margins and
                // alignment from the operation itself.
                if *paragraphs {
                    *text = body.text();
                }
                Ok(())
            }
            DrawingOp::Cells { cells, .. } => {
                let (id, is_table) = (o.id.clone(), o.kind == ObjectKind::Table);
                let Some(table) = o.table.as_mut().filter(|_| is_table) else {
                    return Err(DrawingError::unsupported("cells", format!("object {id} is not a table: `cells` are a table's texts")));
                };
                fits(&id, table.size(), cells)?;
                table.cells.clone_from(cells);
                Ok(())
            }
            DrawingOp::Text { body, layout, paragraphs, warp, .. } => {
                match (o.text.as_mut(), layout, paragraphs) {
                    (Some(_), false, false) => {}
                    (Some(old), false, true) => old.paragraphs.clone_from(&body.paragraphs),
                    (Some(old), true, false) => {
                        let (paragraphs, warp) = (std::mem::take(&mut old.paragraphs), old.warp.take());
                        *old = TextBody { paragraphs, warp, ..body.clone() };
                    }
                    _ => o.text = Some(body.clone()),
                }
                if let (Some(w), Some(t)) = (warp, o.text.as_mut()) {
                    t.warp.clone_from(w);
                }
                Ok(())
            }
            DrawingOp::Reconnect { end, to, point, .. } => {
                if !crate::connect::is_connector(o) {
                    return Err(DrawingError::unsupported("id", format!("object {} is not a connector", o.id)));
                }
                let mut conn = o.connection.clone().unwrap_or_default();
                *(if *end == 0 { &mut conn.start } else { &mut conn.end }) = to.clone();
                if let Some(p) = point {
                    let (p0, p1) = crate::connect::line_ends(&o.frame);
                    o.frame = if *end == 0 { crate::connect::line_frame(*p, p1) } else { crate::connect::line_frame(p0, *p) };
                }
                o.connection = (conn.start.is_some() || conn.end.is_some()).then_some(conn);
                Ok(())
            }
            DrawingOp::Chart { change, .. } => match o.chart.as_mut() {
                Some(c) => change.apply(c),
                None => Err(DrawingError::unsupported("kind", format!("object {} is not a chart", o.id))),
            },
        }
    }
}

/// A frame moved by `dx`, `dy`, turned by `rotate_by` degrees, and mirrored, checked.
pub fn moved(f: &Xfrm, dx: f64, dy: f64, rotate_by: f64, flip_h: bool, flip_v: bool) -> Result<Xfrm> {
    let mut n = *f;
    n.x += dx;
    n.y += dy;
    n.rotation = (n.rotation + rotate_by).rem_euclid(360.0);
    n.flip_h ^= flip_h;
    n.flip_v ^= flip_v;
    check_frame(&n)?;
    Ok(n)
}

/// A frame every kit can keep: finite, sizes from 0 up to [`MAX_LENGTH`], offsets within it.
pub fn check_frame(f: &Xfrm) -> Result<()> {
    if !f.is_finite() {
        return Err(DrawingError::invalid("the frame has a value that is not a number"));
    }
    if f.width < 0.0 || f.height < 0.0 || f.width > MAX_LENGTH || f.height > MAX_LENGTH || f.x.abs() > MAX_LENGTH || f.y.abs() > MAX_LENGTH {
        return Err(DrawingError::invalid(format!("frame sizes are 0 to {MAX_LENGTH} pt and offsets within ±{MAX_LENGTH} pt")));
    }
    Ok(())
}

fn merge_stroke(old: Option<Stroke>, new: &Stroke) -> Stroke {
    if new.none {
        return Stroke { none: true, ..Default::default() };
    }
    let old = old.unwrap_or_default();
    Stroke {
        none: false,
        color: new.color.clone().or(old.color),
        width: new.width.or(old.width),
        dash: new.dash.clone().or(old.dash),
        cap: new.cap.or(old.cap),
        join: new.join.or(old.join),
        head: new.head.or(old.head),
        tail: new.tail.or(old.tail),
    }
}

fn ids(p: &Value) -> Result<Vec<String>> {
    // One way: the objects a `drawing.*` command acts on are a list, `ids`, even for one.
    let list = match (p.get("ids"), p.get("id")) {
        (Some(Value::Array(a)), None) => a.iter().map(id_text).collect::<Option<Vec<_>>>().ok_or_else(|| DrawingError::invalid("`ids` holds ids"))?,
        (_, Some(id)) => {
            return Err(DrawingError::invalid(format!("a `drawing.*` command names its objects in `ids`, a list, not `id`: `ids: [{id}]`")));
        }
        (Some(other), None) => return Err(DrawingError::invalid(format!("`ids` is {other}: a list of ids, `[\"<id>\"]`"))),
        (None, None) => return Err(DrawingError::invalid("missing `ids`: the objects it acts on, a list of ids")),
    };
    if list.is_empty() || list.len() > MAX_IDS {
        return Err(DrawingError::invalid(format!("name 1 to {MAX_IDS} objects")));
    }
    Ok(list)
}

/// Ids are strings; kits whose ids are numbers accept them as numbers too.
fn id_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => n.as_u64().map(|n| n.to_string()),
        _ => None,
    }
}

fn number(p: &Value, key: &str) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|n| n.is_finite()).map(Some).ok_or_else(|| DrawingError::invalid(format!("`{key}` is a number"))),
    }
}

fn frame(v: &Value) -> Result<Xfrm> {
    let f: Xfrm = serde_json::from_value(v.clone()).map_err(|e| {
        member_error::<Xfrm>("frame", v)
            .unwrap_or_else(|| DrawingError::invalid(format!("frame is {{x, y, width, height}} in points, with rotation?, flipH?, flipV?: {e}")))
    })?;
    check_frame(&f)?;
    Ok(f)
}

/// The members of a frame given in part (`{width, height}`), each checked; one it does not name
/// is refused.
fn frame_members(v: &Value) -> Result<FrameMembers> {
    let members = v
        .as_object()
        .ok_or_else(|| DrawingError::invalid(format!("`frame` is {v}: {{x?, y?, width?, height?, rotation?, flipH?, flipV?}} in points")))?;
    if let Some(other) = members.keys().find(|key| !["x", "y", "width", "height", "rotation", "flipH", "flipV"].contains(&key.as_str())) {
        return Err(DrawingError::invalid(format!("`frame` has no `{other}`: it is {{x?, y?, width?, height?, rotation?, flipH?, flipV?}}")));
    }
    if members.is_empty() {
        return Err(DrawingError::invalid("`frame` gives at least one of x, y, width, height, rotation, flipH, flipV"));
    }
    let flag = |key: &str| -> Result<Option<bool>> {
        match members.get(key) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(v) => Err(DrawingError::invalid(format!("`frame.{key}` is {v}: true or false"))),
        }
    };
    let at = |key: &str| -> Result<Option<f64>> {
        number(v, key).map_err(|_| DrawingError::invalid(format!("`frame.{key}` is {}: {}", members[key], member_words(key).unwrap_or_default())))
    };
    Ok(FrameMembers {
        x: at("x")?,
        y: at("y")?,
        width: at("width")?,
        height: at("height")?,
        rotation: at("rotation")?,
        flip_h: flag("flipH")?,
        flip_v: flag("flipV")?,
    })
}

/// The parameters of the shared drawing commands that hold only with a given count or a given
/// object, as a parameter's one-line form says them beside its type: (command, parameter, limit).
pub const PARAMETER_LIMITS: [(&str, &str, &str); 4] = [
    ("drawing.transform", "frame", "with exactly one id"),
    ("drawing.reconnect", "ids", "exactly one connector"),
    (
        "drawing.text",
        "cells",
        "all the words of one table in one step, [[string]] with a text for each of its cells, as drawing.describe gives them; every cell keeps its look; without cell, text and warp",
    ),
    (
        "drawing.text",
        "cell",
        "a table's cell; `text` then takes paragraphs, insets (the cell's margins), verticalAlign, textDirection, and not wrap, autofit, warp, columns",
    ),
];

fn transform(p: &Value) -> Result<DrawingOp> {
    let ids = ids(p)?;
    if let Some(f) = p.get("frame") {
        if ids.len() != 1 {
            return Err(DrawingError::invalid(format!(
                "`frame` sets one object's frame, with exactly one id, and `ids` names {}: give one id per `drawing.transform`, or move several by `dx`/`dy`",
                ids.len()
            )));
        }
        // A whole frame (`x`, `y`, `width` and `height`) replaces the frame, as `drawing.describe`
        // reads it; a frame in part sets the members given and keeps the others (`{width, height}`
        // resizes in place).
        if !["x", "y", "width", "height"].iter().all(|key| f.get(*key).is_some()) {
            let members = frame_members(f)?;
            return Ok(DrawingOp::Transform(FrameChange::Members(ids.into_iter().next().unwrap_or_default(), members)));
        }
        let f = frame(f)?;
        return Ok(DrawingOp::Transform(FrameChange::Set(ids.into_iter().map(|id| (id, f)).collect())));
    }
    let dx = number(p, "dx")?.unwrap_or(0.0);
    let dy = number(p, "dy")?.unwrap_or(0.0);
    let rotate_by = number(p, "rotateBy")?.unwrap_or(0.0);
    if dx.abs() > MAX_LENGTH || dy.abs() > MAX_LENGTH || rotate_by.abs() > 3600.0 {
        return Err(DrawingError::invalid("move or turn out of range"));
    }
    let flag = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(false);
    Ok(DrawingOp::Transform(FrameChange::By { ids, dx, dy, rotate_by, flip_h: flag("flipH"), flip_v: flag("flipV") }))
}

fn format(p: &Value) -> Result<Format> {
    let fill = match p.get("fill") {
        None => None,
        Some(v) => Some(fill(v)?),
    };
    let stroke = match p.get("stroke") {
        None => None,
        Some(v) => Some(stroke(v)?),
    };
    let geometry = match p.get("geometry") {
        None => None,
        Some(v) => Some(geometry(v)?),
    };
    let Format { shadow, glow, soft_edge, reflection, .. } = match p.get("effects") {
        Some(e) => effects(e)?,
        None => Format::default(),
    };
    let placement = match p.get("placement") {
        None => None,
        Some(pl) => Some(serde_json::from_value::<Placement>(pl.clone()).map_err(|e| DrawingError::invalid(format!("placement: {e}")))?),
    };
    // A picture's alternative text, in the member `drawing.describe` reads it from; its image is
    // another picture's insert.
    let description = match p.get("picture") {
        None => None,
        Some(Value::Object(picture)) => {
            if let Some(other) = picture.keys().find(|key| *key != "description") {
                return Err(DrawingError::invalid(format!(
                    "`picture.{other}` is not changed here: `drawing.format` changes a picture's `description`; another image is a new picture's `drawing.insert`"
                )));
            }
            match picture.get("description") {
                Some(Value::Null) => Some(None),
                Some(Value::String(text)) if text.chars().count() <= 10_000 => Some(Some(text.clone())),
                Some(other) => {
                    return Err(DrawingError::invalid(format!("`picture.description` is {other}: a text (at most 10,000 characters) or null")));
                }
                None => return Err(DrawingError::invalid("`picture` gives `description`")),
            }
        }
        Some(other) => return Err(DrawingError::invalid(format!("`picture` is {other}: {{description}}"))),
    };
    if fill.is_none()
        && stroke.is_none()
        && geometry.is_none()
        && shadow.is_none()
        && glow.is_none()
        && soft_edge.is_none()
        && reflection.is_none()
        && placement.is_none()
        && description.is_none()
    {
        return Err(DrawingError::invalid("give `fill`, `stroke`, `geometry`, `effects`, `placement` or `picture`"));
    }
    Ok(Format { fill, stroke, geometry, shadow, glow, soft_edge, reflection, placement, description })
}

/// `effects` as `drawing.describe` gives them, `{shadow?, glow?}`, as the shadow and glow of a
/// [`Format`]: each member given is set (`Some(None)` for `null`: none), each left out is `None`.
fn effects(e: &Value) -> Result<Format> {
    let e = e.as_object().ok_or_else(|| DrawingError::invalid("`effects` is {shadow?, glow?}"))?;
    let (mut shadow, mut glow) = (None, None);
    if let Some(v) = e.get("shadow") {
        shadow = Some(match v {
            Value::Null => None,
            v => {
                let color = model::color_param(v.get("color").unwrap_or(&Value::Null))
                    .map_err(|e| DrawingError::invalid(format!("a shadow's colour: {e}")))?;
                let blur = number(v, "blur")?.unwrap_or(4.0);
                let distance = number(v, "distance")?.unwrap_or(3.0);
                let angle = number(v, "angle")?.unwrap_or(45.0);
                if !(0.0..=200.0).contains(&blur) || !(0.0..=200.0).contains(&distance) {
                    return Err(DrawingError::invalid("a shadow's blur and distance are 0 to 200 pt"));
                }
                Some(crate::model::Shadow { color, blur, distance, angle: angle.rem_euclid(360.0) })
            }
        });
    }
    if let Some(v) = e.get("glow") {
        glow = Some(match v {
            Value::Null => None,
            v => {
                let color =
                    model::color_param(v.get("color").unwrap_or(&Value::Null)).map_err(|e| DrawingError::invalid(format!("a glow's colour: {e}")))?;
                let size = number(v, "size")?.unwrap_or(5.0);
                if !(0.0..=150.0).contains(&size) {
                    return Err(DrawingError::invalid("a glow is 0 to 150 pt"));
                }
                Some(crate::model::Glow { color, size })
            }
        });
    }
    let soft_edge = match e.get("softEdge") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => Some(Some(v.as_f64().filter(|size| (0.0..=1584.0).contains(size)).ok_or_else(|| {
            DrawingError::invalid(format!("`effects.softEdge` is {v}: the points the shape fades out over inside its outline, 0 to 1584"))
        })?)),
    };
    let reflection = match e.get("reflection") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => Some(Some(reflection(v)?)),
    };
    if let Some(other) = e.keys().find(|key| !["shadow", "glow", "softEdge", "reflection"].contains(&key.as_str())) {
        return Err(DrawingError::invalid(format!("`effects` has no `{other}`: it is {{shadow?, glow?, softEdge?, reflection?}}")));
    }
    Ok(Format { shadow, glow, soft_edge, reflection, ..Format::default() })
}

/// The members a reflection takes, as `office.Reflection` stores them.
const REFLECTION_MEMBERS: [&str; 14] = [
    "blur",
    "startOpacity",
    "startPosition",
    "endOpacity",
    "endPosition",
    "distance",
    "scaleX",
    "scaleY",
    "angle",
    "fadeAngle",
    "skewX",
    "skewY",
    "align",
    "rotateWithShape",
];

/// A reflection in the stored members; one it does not name, or a value out of range, is refused.
fn reflection(v: &Value) -> Result<crate::stored::Reflection> {
    let members = v.as_object().ok_or_else(|| {
        DrawingError::invalid(format!("`effects.reflection` is {v}: an object, {{blur?, startOpacity?, endOpacity?, endPosition?, distance?, …}}"))
    })?;
    if let Some(other) = members.keys().find(|key| !REFLECTION_MEMBERS.contains(&key.as_str())) {
        return Err(DrawingError::invalid(format!("`effects.reflection` has no `{other}`: it takes {}", REFLECTION_MEMBERS.join(", "))));
    }
    let r: crate::stored::Reflection = serde_json::from_value(v.clone()).map_err(|e| DrawingError::invalid(format!("`effects.reflection`: {e}")))?;
    let ratio = |x: f64| (0.0..=1.0).contains(&x);
    if !ratio(r.start_alpha)
        || !ratio(r.end_alpha)
        || !ratio(r.start_pos)
        || !ratio(r.end_pos)
        || !(0.0..=1584.0).contains(&r.blur)
        || !(0.0..=1584.0).contains(&r.distance)
    {
        return Err(DrawingError::invalid("a reflection's opacities and positions are 0 to 1, its blur and distance 0 to 1584 pt"));
    }
    Ok(r)
}

/// The forms of a fill a command takes.
const FILL_FORMS: &str = "a fill is {color}, {gradient: {stops: [{position, color}], angle?, path?}}, {pattern: {preset, fg, bg}}, {background: true}, or {none: true}, each colour \
     {rgb|theme, alpha?, mods?}";

/// A fill a command gives: `{color}`, `{gradient}` or `{none: true}`, each colour an object
/// ([`model::color_param`]). A string is refused with the object it stands for; so is any colour that
/// does not read, with its reason.
fn fill(v: &Value) -> Result<Fill> {
    if let Value::String(s) = v {
        let why = if s.eq_ignore_ascii_case("none") {
            format!("fill is an object, not the string `{s:?}`: write {{\"none\": true}}")
        } else {
            format!("fill: {}, inside {{\"color\": ...}}", model::string_colour(s))
        };
        return Err(DrawingError::invalid(format!("{why}; {FILL_FORMS}")));
    }
    let stops = v.pointer("/gradient/stops").and_then(Value::as_array).into_iter().flatten().filter_map(|s| s.get("color"));
    let pattern = ["fg", "bg"].into_iter().filter_map(|k| v.get("pattern").and_then(|p| p.get(k)));
    if let Some(preset) = v.pointer("/pattern/preset").and_then(Value::as_str)
        && !crate::drawingml::is_pattern_preset(preset)
    {
        return Err(DrawingError::unsupported("fill.pattern.preset", format!("pattern `{preset}`")));
    }
    for c in v.get("color").into_iter().chain(stops).chain(pattern) {
        if let Err(e) = model::color_param(c) {
            return Err(DrawingError::invalid(format!("fill colour: {e}")));
        }
    }
    Fill::from_value(v).ok_or_else(|| DrawingError::invalid(FILL_FORMS))
}

/// The first run colour of `paras` (at `at`, `text.paragraphs`) given as a string, refused with
/// the colour object it stands for.
fn run_colours(paras: &Value, at: &str) -> Result<()> {
    for (i, para) in paras.as_array().into_iter().flatten().enumerate() {
        if let Some(Value::String(s)) = para.get("bulletColor") {
            return Err(DrawingError::invalid(format!("{at}[{i}].bulletColor: {}", model::string_colour(s))));
        }
        for (j, run) in para.get("runs").and_then(Value::as_array).into_iter().flatten().enumerate() {
            for key in ["color", "highlight"] {
                if let Some(Value::String(s)) = run.get(key) {
                    return Err(DrawingError::invalid(format!("{at}[{i}].runs[{j}].{key}: {}", model::string_colour(s))));
                }
            }
        }
    }
    Ok(())
}

fn stroke(v: &Value) -> Result<Stroke> {
    if v.get("none").and_then(Value::as_bool) == Some(true) {
        return Ok(Stroke { none: true, ..Default::default() });
    }
    let color = match v.get("color") {
        None => None,
        Some(c) => Some(model::color_param(c).map_err(|e| DrawingError::invalid(format!("stroke color: {e}")))?),
    };
    let width = number(v, "width")?;
    if width.is_some_and(|w| !(0.0..=1584.0).contains(&w)) {
        return Err(DrawingError::invalid("stroke width is 0 to 1584 pt"));
    }
    let dash = match v.get("dash").and_then(Value::as_str) {
        None => None,
        Some(d) if model::DASHES.contains(&d) => Some(d.to_string()),
        Some(d) => return Err(DrawingError::invalid(format!("unknown dash `{d}`"))),
    };
    fn word<T: serde::de::DeserializeOwned>(v: &Value, key: &str, words: &str) -> Result<Option<T>> {
        match v.get(key) {
            None => Ok(None),
            Some(given) => {
                serde_json::from_value(given.clone()).map(Some).map_err(|_| DrawingError::invalid(format!("stroke `{key}` is {words}, not {given}")))
            }
        }
    }
    let ends = "{kind: none|triangle|stealth|diamond|oval|arrow, width?: small|medium|large, length?: small|medium|large}";
    Ok(Stroke {
        none: false,
        color,
        width,
        dash,
        cap: word(v, "cap", "flat, round or square")?,
        join: word(v, "join", "round, bevel or miter")?,
        head: word(v, "head", ends)?,
        tail: word(v, "tail", ends)?,
    })
}

fn geometry(v: &Value) -> Result<Geometry> {
    // Name the accepted geometry shapes when the untagged enum cannot be decoded.
    let g: Geometry = serde_json::from_value(v.clone()).map_err(|_| {
        DrawingError::invalid(
            "geometry is {preset, adjust?: {guide: value}} (for example {\"preset\": \"roundRect\", \"adjust\": {\"adj\": 16667}}) or {paths: [...]}",
        )
    })?;
    match &g {
        Geometry::Preset { preset, adjust } => {
            if crate::preset::info(preset).is_none() {
                return Err(DrawingError::unsupported("geometry.preset", format!("preset `{preset}` is not drawn")));
            }
            if adjust.len() > 16 || adjust.iter().any(|(k, v)| model::guide_index(k).is_none() || !v.is_finite()) {
                return Err(DrawingError::invalid("adjust values are numbers named adj, adj1…adj16"));
            }
            check_guide_values(adjust)?;
        }
        Geometry::Custom { paths } => {
            if paths.is_empty() || paths.len() > 1000 || paths.iter().any(|p| p.d.len() > 1_000_000 || !(p.width.is_finite() && p.height.is_finite()))
            {
                return Err(DrawingError::invalid("1 to 1000 custom paths of reasonable size"));
            }
        }
    }
    Ok(g)
}

/// A guide value is a whole number of the guide's own unit, and a file keeps it whole: a number
/// between 0 and 1 is a fraction of the shape (`0.2` for a fifth), which a file would keep as 0.
fn check_guide_values(adjust: &std::collections::BTreeMap<String, f64>) -> Result<()> {
    let Some((name, value)) = adjust.iter().find(|(_, v)| v.abs() > 0.0 && v.abs() < 1.0) else { return Ok(()) };
    let right = (value * 100_000.0).round();
    let right = if right == 0.0 { String::new() } else { format!("; a fraction of {value} is {{\"{name}\": {right}}}") };
    Err(DrawingError::invalid(format!(
        "adjust `{name}` is {value}: a guide value is no fraction but a whole number in the guide's own unit, 100000 for the whole \
         (an angle: 60000 for a degree){right}"
    )))
}

/// What `text` is, for the error when it is not: the text object, the one form every kit takes.
const TEXT_FORMS: &str = "`text` is the text object `drawing.describe` gives: \
     {paragraphs?: [{runs: [{text, fontFamily?, fontFamilyEastAsian?, fontFamilyComplexScript?, themeFont?, themeFontEastAsian?, themeFontComplexScript?, fontSize?, bold?, italic?, underline?, color?, strikethrough?, baseline?, highlight?, caps?, \
     spacing?, stroke?, effects?}], align?, indentLeft?, indentRight?, indentFirstLine?, lineSpacing?, spaceBefore?, spaceAfter?, bullet?, \
     bulletColor?, bulletSize?, rightToLeft?, level?}], \
     verticalAlign?, insets?, wrap?, autofit?, warp?, textDirection?, columns?, columnSpacing?} \
     (without `paragraphs` it lays the text out and keeps the paragraphs)";

/// What a member agents write most takes, in words, for an error that names the member.
fn member_words(key: &str) -> Option<String> {
    Some(match key {
        "text" => "a string".into(),
        "fontFamily" | "fontFamilyEastAsian" | "fontFamilyComplexScript" => "a font family's name, a string".into(),
        "themeFont" => format!("one of {}", crate::stored::THEME_FONT_WORDS.join(", ")),
        "themeFontEastAsian" => format!("one of {}", crate::stored::THEME_FONT_EAST_ASIAN_WORDS.join(", ")),
        "themeFontComplexScript" => format!("one of {}", crate::stored::THEME_FONT_COMPLEX_SCRIPT_WORDS.join(", ")),
        "fontSize" => "a number of points, 1 to 4000".into(),
        "bold" | "italic" | "wrap" | "flipH" | "flipV" => "true or false".into(),
        "underline" => format!("one of the words {}", crate::stored::Underline::WORDS.join(", ")),
        "color" | "bulletColor" | "highlight" => "a colour object, {\"rgb\": \"#RRGGBB\"} or {\"theme\": \"accent1\"}, with `alpha` (0 to 1) and `mods` when needed: \"mods\": [{\"kind\": \"luminanceMultiply\", \"amount\": 0.75}]".into(),
        "align" => "one of auto, left, center, right, justify, distributed".into(),
        "alignLast" => "one of left, center, right, justify".into(),
        "justifyBy" => "one of space, character, kashida".into(),
        "indentLeft" | "indentRight" | "indentFirstLine" => "a number of points (indentFirstLine below 0 hangs)".into(),
        "lineSpacing" => crate::stored::SPACING_FORMS.into(),
        "spaceBefore" | "spaceAfter" => crate::stored::GAP_FORMS.into(),
        "bulletSize" => "a fraction of the text's size, 0.25 to 4".into(),
        "rightToLeft" => "true or false".into(),
        "stroke" => "a stroke as stored, {\"color\"?, \"width\"?, …} (office.Stroke)".into(),
        "effects" => "effects as stored, {\"shadow\"?, \"glow\"?, …} (office.Effects)".into(),
        "bullet" => "{\"kind\": \"none\"}, {\"kind\": \"character\", \"character\": \"•\"} or {\"kind\": \"numbered\", \"scheme\": \"arabicPeriod\", \"startAt\"?: n}".into(),
        "level" => "a whole number, 0 to 8".into(),
        "runs" => "a list of runs, [{\"text\": \"...\"}]".into(),
        "paragraphs" => "a list of paragraphs, [{\"runs\": [...]}]".into(),
        "insets" => "four sides by name, {\"left\", \"top\", \"right\", \"bottom\"} in points".into(),
        "verticalAlign" => "one of top, center, bottom".into(),
        "autofit" => "{\"kind\": \"none\"}, {\"kind\": \"resize\"} or {\"kind\": \"shrink\", \"fontScale\"?, \"lineSpacingReduction\"?}".into(),
        "strikethrough" => "one of none, single, double".into(),
        "baseline" => "a fraction of the size, -1 to 1 (0.3 superscript, -0.25 subscript)".into(),
        "caps" => "one of none, small, all".into(),
        "spacing" => "a number of points between characters".into(),
        "textDirection" => "one of horizontal, vertical, vertical270, stacked, stackedRightToLeft, eastAsianVertical, mongolianVertical".into(),
        "columns" => "a whole number of columns, 1 to 16".into(),
        "columnSpacing" => "a number of points between columns".into(),
        "x" | "y" | "width" | "height" => "a number of points".into(),
        "rotation" => "a number of degrees".into(),
        _ => return None,
    })
}

/// The first member of `given` (an object at `at`) that `T` refuses read alone, named with what
/// it is and what the member takes: `text.paragraphs[0].runs[1].underline is true: one of the
/// words …`. `None` when every member reads alone (the refusal is about them together).
fn member_error<T: serde::de::DeserializeOwned>(at: &str, given: &Value) -> Option<DrawingError> {
    let members = given.as_object()?;
    members.iter().find_map(|(key, value)| {
        let alone = json!({ key.clone(): value.clone() });
        let error = serde_json::from_value::<T>(alone).err().filter(|error| !error.to_string().starts_with("missing field"))?;
        let unknown = error.to_string().contains("unknown field");
        let takes = if unknown { format!("it has no member `{key}`") } else { member_words(key).unwrap_or_else(|| error.to_string()) };
        Some(if unknown {
            DrawingError::invalid(format!("`{at}` has `{key}`, which it does not take ({error})"))
        } else {
            DrawingError::invalid(format!("`{at}.{key}` is {value}: {takes}"))
        })
    })
}

/// The members of a text object (DR8).
const TEXT_MEMBERS: [&str; 9] = model::TEXT_BODY_MEMBERS;

/// The members of a text object that lay the text out.
const LAYOUT_MEMBERS: [&str; 7] = ["verticalAlign", "insets", "wrap", "autofit", "textDirection", "columns", "columnSpacing"];

/// Where paragraphs (`at`, e.g. `paragraphs` or `text.paragraphs`) fail to read: the first run or
/// paragraph serde refuses, with serde's reason, so the agent sees which field is wrong.
fn paragraphs_error(paras: &Value, at: &str, e: &serde_json::Error) -> DrawingError {
    let Some(list) = paras.as_array() else { return DrawingError::invalid(format!("{at} is a list of paragraphs, {{runs: [...], align?}}")) };
    for (i, para) in list.iter().enumerate() {
        for (j, run) in para.get("runs").and_then(Value::as_array).into_iter().flatten().enumerate() {
            if let Err(e) = serde_json::from_value::<model::Run>(run.clone()) {
                let hint = if run.get("fontFamily").is_some_and(Value::is_object) {
                    "; `fontFamily` is the family's name, and fontSize, bold, italic, underline and color are fields of the run itself"
                } else {
                    ""
                };
                let place = format!("{at}[{i}].runs[{j}]");
                return match member_error::<model::Run>(&place, run) {
                    Some(named) => DrawingError::invalid(format!("{}{hint}", named.message)),
                    None => DrawingError::invalid(format!("{place}: {e}{hint}")),
                };
            }
        }
        if let Err(e) = serde_json::from_value::<model::Paragraph>(para.clone()) {
            let place = format!("{at}[{i}]");
            return member_error::<model::Paragraph>(&place, para).unwrap_or_else(|| DrawingError::invalid(format!("{place}: {e}")));
        }
    }
    DrawingError::invalid(format!("{at}: {e}"))
}

/// `text` given as the text object `drawing.describe` gives; `None` for a string or no `text`.
fn text_object(p: &Value) -> Result<Option<TextBody>> {
    match p.get("text") {
        None | Some(Value::String(_)) => Ok(None),
        Some(Value::Object(o)) if TEXT_MEMBERS.iter().any(|k| o.contains_key(*k)) => {
            // The warp is read by `warp`, which also takes a preset's name alone.
            if let Some(paras) = o.get("paragraphs") {
                run_colours(paras, "text.paragraphs")?;
            }
            let mut t = o.clone();
            t.remove("warp");
            let alone = Value::Object(t);
            serde_json::from_value(alone.clone()).map(Some).map_err(|e| {
                let located = o.get("paragraphs").map(|paras| paragraphs_error(paras, "text.paragraphs", &e));
                match located {
                    Some(located) if located.message.starts_with("text.paragraphs[") || located.message.starts_with("`text.paragraphs[") => located,
                    _ => member_error::<TextBody>("text", &alone).unwrap_or_else(|| DrawingError::invalid(format!("text: {e}; {TEXT_FORMS}"))),
                }
            })
        }
        Some(_) => Err(DrawingError::invalid(TEXT_FORMS)),
    }
}

/// Whether `text` gives paragraphs: a string, or a text object with `paragraphs`.
fn text_has_paragraphs(p: &Value) -> bool {
    match p.get("text") {
        None => false,
        Some(Value::Object(t)) => t.contains_key("paragraphs") || !TEXT_MEMBERS.iter().any(|k| t.contains_key(*k)),
        Some(_) => true,
    }
}

/// Whether `text` is a text object that says how the text is laid out.
fn text_lays_out(p: &Value) -> bool {
    p.get("text").and_then(Value::as_object).is_some_and(|t| LAYOUT_MEMBERS.iter().any(|k| t.contains_key(*k)))
}

/// The layout of a text object; its paragraphs are left to the caller.
fn layout(given: Option<&TextBody>) -> TextBody {
    given.map(|g| TextBody { paragraphs: Vec::new(), ..g.clone() }).unwrap_or_default()
}

/// `drawing.text` with a text object without `paragraphs`: the layout, no paragraphs.
fn layout_only(p: &Value) -> Result<TextBody> {
    let body = layout(text_object(p)?.as_ref());
    check_text(&body)?;
    Ok(body)
}

fn text(p: &Value) -> Result<TextBody> {
    let given = text_object(p)?;
    let mut body = layout(given.as_ref());
    body.paragraphs = match (p.get("text"), given) {
        (Some(Value::String(t)), _) => TextBody::plain(t).paragraphs,
        (_, Some(given)) => given.paragraphs,
        _ => return Err(DrawingError::invalid(format!("give `text`; {TEXT_FORMS}"))),
    };
    check_text(&body)?;
    Ok(body)
}

/// The members of `drawing.text`'s `text` a table's cell holds, with `cell: {row, column}`:
/// its paragraphs, its margins (`insets`), its vertical alignment and its text direction.
pub const CELL_TEXT_MEMBERS: [&str; 4] = ["paragraphs", "insets", "verticalAlign", "textDirection"];

/// The members of a text object a table's cell cannot hold, each with the reason.
pub const NOT_IN_A_CELL: [(&str, &str); 5] = [
    ("wrap", "a cell's text always wraps within its column"),
    ("autofit", "a cell's row grows to fit its text; size the text with `fontSize` instead"),
    ("warp", "a cell's text is not warped"),
    ("columns", "a cell's text runs in one column"),
    ("columnSpacing", "a cell's text runs in one column"),
];

/// `cell: {row, column}` of `drawing.text`, with a `text` that holds only what a cell holds
/// ([`CELL_TEXT_MEMBERS`]); `None` without `cell`.
fn cell_text(p: &Value) -> Result<Option<crate::table::CellAt>> {
    let Some(given) = p.get("cell") else { return Ok(None) };
    let at: crate::table::CellAt =
        serde_json::from_value(given.clone()).map_err(|_| DrawingError::invalid("`cell` is {row, column}, each counted from 0"))?;
    if p.get("warp").is_some() {
        return Err(DrawingError::invalid(format!("a table's cell has no `warp`: {}", NOT_IN_A_CELL[2].1)));
    }
    if let Some(members) = p.get("text").and_then(Value::as_object)
        && let Some((member, why)) = NOT_IN_A_CELL.iter().find(|(member, _)| members.contains_key(*member))
    {
        return Err(DrawingError::invalid(format!(
            "a table's cell has no `{member}`: {why}. With `cell`, `text` takes {}",
            CELL_TEXT_MEMBERS.join(", ")
        )));
    }
    Ok(Some(at))
}

/// `drawing.text {ids, cells}`: the texts of one table, a list of rows, each a list of strings.
fn table_text(ids: Vec<String>, given: &Value, p: &Value) -> Result<DrawingOp> {
    const FORM: &str = "`cells` is a table's texts as `drawing.describe` gives them, a row of strings for each of its rows: [[\"Region\", \"Sales\"], [\"East\", \"10\"]]";
    if let Some(other) = ["cell", "text", "warp"].into_iter().find(|other| p.get(*other).is_some()) {
        return Err(DrawingError::invalid(format!(
            "`cells` writes the words of a whole table and goes without `{other}`: one cell with its paragraphs and look is `cell` with `text`, in a step of its own"
        )));
    }
    let [id] = <[String; 1]>::try_from(ids).map_err(|_| DrawingError::invalid("`cells` is one table's texts: `ids` names that table alone"))?;
    Ok(DrawingOp::Cells { id, cells: rows_of_texts(given, FORM)? })
}

/// A list of rows, each a list of texts, as `cells` gives a table's words; `form` says how they are
/// written, for what is given in another form.
pub fn rows_of_texts(given: &Value, form: &str) -> Result<Vec<Vec<String>>> {
    let rows = given.as_array().filter(|rows| !rows.is_empty()).ok_or_else(|| DrawingError::invalid(form))?;
    let mut cells = Vec::with_capacity(rows.len());
    for (r, row) in rows.iter().enumerate() {
        let row = row.as_array().ok_or_else(|| DrawingError::invalid(format!("`cells[{r}]` is {row}: {form}")))?;
        let texts = row.iter().enumerate().map(|(c, text)| {
            let why = if text.is_null() { "an empty cell is \"\", and one that stays is written as it reads" } else { "a cell's text is a string" };
            text.as_str().map(str::to_owned).ok_or_else(|| DrawingError::invalid(format!("`cells[{r}][{c}]` is {text}: {why}; {form}")))
        });
        cells.push(texts.collect::<Result<Vec<String>>>()?);
    }
    if cells.iter().flatten().map(|text| text.chars().count()).sum::<usize>() > model::MAX_TEXT {
        return Err(DrawingError::invalid("text too long"));
    }
    Ok(cells)
}

/// Whether `cells` has a text for each cell of table `id`, of `rows` rows and `columns` columns, and
/// none more: a table's rows and columns are not made by writing in it.
pub fn fits(id: &str, (rows, columns): (usize, usize), cells: &[Vec<String>]) -> Result<()> {
    let has = format!("table {id} has {rows} rows and {columns} columns");
    if cells.len() != rows {
        return Err(DrawingError::invalid(format!("`cells` has {} rows, and {has}: write each row, or insert or delete rows first", cells.len())));
    }
    if let Some((r, row)) = cells.iter().enumerate().find(|(_, row)| row.len() != columns) {
        return Err(DrawingError::invalid(format!("`cells[{r}]` has {} texts, and {has}: write each cell of the row", row.len())));
    }
    Ok(())
}

/// Refuses paragraphs given beside `text` (`command` names the command): they go in `text`.
fn no_paragraphs(command: &str, p: &Value) -> Result<()> {
    if p.get("paragraphs").is_some() {
        return Err(DrawingError::invalid(format!("{command} has no `paragraphs`: give the paragraphs in `text`; {TEXT_FORMS}")));
    }
    Ok(())
}

/// A chart, a picture and a table have no text, outline, fill, line, effects or warp of an object's
/// own: given to `drawing.insert` they are refused, each naming where that is said instead. The plain
/// rectangle every described object has for its `geometry` is taken, so a description inserts.
fn only_its_own_members(kind: ObjectKind, p: &Value) -> Result<()> {
    let (name, instead): (&str, [&str; 2]) = match kind {
        ObjectKind::Chart => ("chart", ["its title is `chart.title`, the look of all its text `chart.text`", "its look is in `chart`"]),
        ObjectKind::Picture => ("picture", ["its alternative text is `picture.description`", "it is the image as it is"]),
        ObjectKind::Table => ("table", ["its text is `table.cells`", "its look is `table.style` and `table.fills`"]),
        ObjectKind::Shape | ObjectKind::TextBox | ObjectKind::Ink | ObjectKind::Group => return Ok(()),
    };
    for member in ["text", "warp", "geometry", "fill", "stroke", "effects"] {
        let Some(given) = p.get(member) else { continue };
        let plain = |of: &serde_json::Map<String, Value>| {
            of.get("preset") == Some(&json!("rect"))
                && of.iter().all(|(name, value)| name == "preset" || (name == "adjust" && value.as_object().is_some_and(serde_json::Map::is_empty)))
        };
        if member == "geometry" && given.as_object().is_some_and(plain) {
            continue;
        }
        let instead = instead[usize::from(!matches!(member, "text" | "warp"))];
        return Err(DrawingError::unsupported(member, format!("a {name} takes no `{member}`: {instead}")));
    }
    Ok(())
}

/// `warp`: a preset name, `{preset, adjust}`, or `null` to remove the warp; `None` when absent.
fn warp(p: &Value) -> Result<Option<Option<model::Warp>>> {
    let w = match p.get("warp").or_else(|| p.get("text").and_then(|t| t.get("warp"))) {
        None => return Ok(None),
        Some(Value::Null) => return Ok(Some(None)),
        Some(Value::String(name)) => model::Warp { preset: name.clone(), ..Default::default() },
        Some(w) => serde_json::from_value::<model::Warp>(w.clone()).map_err(|e| DrawingError::invalid(format!("warp: {e}")))?,
    };
    check_warp(&w)?;
    Ok(Some((w.preset != "textPlain").then_some(w)))
}

fn check_warp(w: &model::Warp) -> Result<()> {
    if !crate::warp::is_warp(&w.preset) {
        return Err(DrawingError::unsupported("warp", format!("no text warp `{}`", w.preset)));
    }
    if w.adjust.len() > 8 || w.adjust.values().any(|v| !v.is_finite()) {
        return Err(DrawingError::invalid("warp adjust values"));
    }
    check_guide_values(&w.adjust)
}

fn check_text(body: &TextBody) -> Result<()> {
    if let Some(w) = &body.warp {
        check_warp(w)?;
    }
    let runs: usize = body.paragraphs.iter().map(|p| p.runs.len()).sum();
    let chars: usize = body.paragraphs.iter().flat_map(|p| &p.runs).map(|r| r.text.chars().count()).sum();
    if body.paragraphs.len() > model::MAX_ITEMS || runs > model::MAX_ITEMS || chars > model::MAX_TEXT {
        return Err(DrawingError::invalid("text too long"));
    }
    if body.insets.iter().any(|v| !v.is_finite() || !(0.0..=1584.0).contains(v)) {
        return Err(DrawingError::invalid("insets are 0 to 1584 pt"));
    }
    for p in &body.paragraphs {
        if [p.indent_left, p.indent_right, p.indent_first_line].into_iter().flatten().any(|v| !v.is_finite() || v.abs() > 1584.0) {
            return Err(DrawingError::invalid("paragraph indents are within ±1584 pt"));
        }
        let spaced = |s: &model::Spacing| match s {
            model::Spacing::Lines { value } | model::Spacing::Points { value } | model::Spacing::AtLeast { value } => {
                value.is_finite() && (0.0..=1584.0).contains(value)
            }
            model::Spacing::Auto => true,
        };
        if [&p.line_spacing, &p.space_before, &p.space_after].into_iter().flatten().any(|s| !spaced(s)) {
            return Err(DrawingError::invalid("paragraph spacing is 0 to 1584 (lines or pt)"));
        }
        if p.level.is_some_and(|level| level > 8) {
            return Err(DrawingError::invalid("a paragraph's `level` is 0 to 8"));
        }
        if p.bullet_size.is_some_and(|size| !size.is_finite() || !(0.25..=4.0).contains(&size)) {
            return Err(DrawingError::invalid("a paragraph's `bulletSize` is 0.25 to 4 times the text's"));
        }
        if p.bullet_color.as_ref().is_some_and(|c| !model::colour_is_valid(c)) {
            return Err(DrawingError::invalid("bullet colour"));
        }
    }
    if body.columns.is_some_and(|columns| !(1..=16).contains(&columns))
        || body.column_spacing.is_some_and(|gap| !gap.is_finite() || !(0.0..=1584.0).contains(&gap))
    {
        return Err(DrawingError::invalid("`columns` is 1 to 16 and `columnSpacing` 0 to 1584 pt"));
    }
    for r in body.paragraphs.iter().flat_map(|p| &p.runs) {
        if r.baseline.is_some_and(|b| !b.is_finite() || !(-1.0..=1.0).contains(&b)) || r.spacing.is_some_and(|x| !x.is_finite() || x.abs() > 1584.0) {
            return Err(DrawingError::invalid("a run's `baseline` is -1 to 1 and its `spacing` within ±1584 pt"));
        }
        if r.highlight.as_ref().is_some_and(|c| !model::colour_is_valid(c)) {
            return Err(DrawingError::invalid("run highlight"));
        }
        if r.font_size.is_some_and(|s| !(1.0..=4000.0).contains(&s)) {
            return Err(DrawingError::invalid("`fontSize` is 1 to 4000 pt"));
        }
        if r.color.as_ref().is_some_and(|c| !model::colour_is_valid(c)) {
            return Err(DrawingError::invalid("run color"));
        }
    }
    Ok(())
}

fn insert(p: &Value) -> Result<DrawingObject> {
    let kind: ObjectKind = match p.get("kind") {
        None => ObjectKind::Shape,
        Some(k) => serde_json::from_value(k.clone())
            .map_err(|_| DrawingError::unsupported("kind", "KitDrawing inserts `shape`, `textBox`, `chart`, `table`, and `picture`"))?,
    };
    if kind == ObjectKind::Group {
        return Err(DrawingError::unsupported("kind", "a group is made with `drawing.group`"));
    }
    if kind != ObjectKind::Chart && p.get("chart").is_some() {
        return Err(DrawingError::invalid("`chart` is for `kind: \"chart\"`"));
    }
    only_its_own_members(kind, p)?;
    let mut o = DrawingObject { kind, ..Default::default() };
    match (kind, p.get("table")) {
        (ObjectKind::Table, Some(table)) => o.table = Some(crate::table::TableSpec::parse(table)?),
        (ObjectKind::Table, None) => {
            return Err(DrawingError::invalid(
                "a table is inserted with `table`: {cells: [[\"A\", \"B\"], [\"1\", \"2\"]], widths?, heights?, style?, …}",
            ));
        }
        (_, Some(_)) => return Err(DrawingError::invalid("`table` is for `kind: \"table\"`")),
        (_, None) => {}
    }
    match (kind, p.get("picture")) {
        (ObjectKind::Picture, Some(given)) => {
            let picture: model::PictureSpec = serde_json::from_value(given.clone()).map_err(|e| {
                DrawingError::invalid(format!("`picture` is {{path, description?}} or, as `drawing.describe` gives it, {{media, description?}}: {e}"))
            })?;
            // As described (`media`, a picture already in the document) or from a new image file
            // (`path`, in the workspace): one of them.
            let path = picture.path.as_deref().map(str::trim).filter(|path| !path.is_empty());
            let media = picture.media.as_deref().map(str::trim).filter(|media| !media.is_empty());
            if path.is_some() == media.is_some() {
                return Err(DrawingError::invalid(
                    "a picture is inserted as `drawing.describe` gives it, `picture: {media}` (a picture already in the document), or from an image file, `picture: {path}` (its path in the workspace): one of them",
                ));
            }
            o.picture = Some(picture);
        }
        (ObjectKind::Picture, None) => {
            return Err(DrawingError::invalid("a picture is inserted with `picture: {path}`, an image file in the workspace"));
        }
        (_, Some(_)) => return Err(DrawingError::invalid("`picture` is for `kind: \"picture\"`")),
        (_, None) => {}
    }
    if kind == ObjectKind::Chart {
        // A sample chart of the type asked for, then the members given (DR16).
        let given = p.get("chart").cloned().unwrap_or_else(|| json!({}));
        let start = match given.get("kind") {
            Some(Value::String(k)) => {
                crate::chart::ChartKind::parse(k).ok_or_else(|| DrawingError::unsupported("chart.kind", format!("chart type `{k}`")))?
            }
            _ => crate::chart::ChartKind::Column,
        };
        let mut spec = crate::chart::ChartSpec::sample(start.clone());
        if start.is_pie() {
            spec.series.truncate(1);
            spec.y_axis.gridlines = false;
            spec.legend = Some(crate::chart::LegendPos::Right);
        }
        if given.as_object().is_some_and(|m| m.keys().any(|k| k != "kind")) {
            let mut given = given;
            crate::chart::new_chart_axes(&mut given, &start);
            crate::chart::ChartChange::parse(&given)?.apply(&mut spec)?;
        }
        o.chart = Some(spec);
    }
    o.geometry = match p.get("geometry") {
        Some(g) => geometry(g)?,
        None => Geometry::preset("rect"),
    };
    if let Some(f) = p.get("frame") {
        o.frame = frame(f)?;
    }
    if let Some(pl) = p.get("placement") {
        o.placement = serde_json::from_value::<Placement>(pl.clone()).map_err(|e| DrawingError::invalid(format!("placement: {e}")))?;
    }
    if let Some(v) = p.get("fill") {
        o.fill = Some(fill(v)?);
    }
    if let Some(v) = p.get("stroke") {
        o.stroke = Some(stroke(v)?);
    }
    if let Some(e) = p.get("effects") {
        let Format { shadow, glow, soft_edge, reflection, .. } = effects(e)?;
        let e = model::Effects { shadow: shadow.flatten(), glow: glow.flatten(), soft_edge: soft_edge.flatten(), reflection: reflection.flatten() };
        o.effects = (!e.is_empty()).then_some(e);
    }
    no_paragraphs("drawing.insert", p)?;
    if p.get("text").is_some() {
        o.text = Some(text(p)?);
    } else if kind == ObjectKind::TextBox {
        o.text = Some(TextBody::plain(""));
    }
    if let Some(w) = warp(p)? {
        o.text.get_or_insert_with(TextBody::default).warp = w;
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Color;
    use kition_kdm::color::Rgb;

    #[test]
    fn insert_takes_defaults_and_checks_values() {
        let op = DrawingOp::parse(
            "drawing.insert",
            &json!({ "geometry": { "preset": "ellipse" }, "frame": { "x": 10, "y": 20, "width": 100, "height": 50 }, "fill": { "color": { "rgb": "#FF0000" } }, "text": "Hi" }),
        )
        .unwrap();
        let DrawingOp::Insert(o) = op else { panic!() };
        assert_eq!(o.geometry, Geometry::preset("ellipse"));
        assert_eq!(o.fill, Some(Fill::Solid(Color::rgb(Rgb(255, 0, 0)))));
        assert_eq!(o.text.unwrap().text(), "Hi");
        let tb = DrawingOp::parse("drawing.insert", &json!({ "kind": "textBox" })).unwrap();
        assert!(matches!(tb, DrawingOp::Insert(o) if o.text.is_some() && o.kind == ObjectKind::TextBox));
        let bad = DrawingOp::parse("drawing.insert", &json!({ "kind": "video" })).unwrap_err();
        assert_eq!((bad.code, bad.property.as_deref()), ("unsupported", Some("kind")));
        assert_eq!(DrawingOp::parse("drawing.insert", &json!({ "geometry": { "preset": "noSuchShape" } })).unwrap_err().code, "unsupported");
        assert_eq!(
            DrawingOp::parse("drawing.insert", &json!({ "frame": { "x": 0, "y": 0, "width": -5, "height": 1 } })).unwrap_err().code,
            "invalid"
        );
        assert_eq!(DrawingOp::parse("drawing.insert", &json!({ "fill": { "color": "nope" } })).unwrap_err().code, "invalid");
    }

    /// What an object of the kind cannot hold is refused and named, never dropped: a `chart` without
    /// `kind: "chart"`, and the text and the look of a shape on a chart, a picture or a table.
    #[test]
    fn insert_refuses_what_the_kind_does_not_take() {
        let chart = json!({ "kind": "pie", "title": "Share", "categories": ["A", "B"], "series": [{ "name": "S", "values": [1, 2] }] });
        for kind in [None, Some("shape"), Some("textBox"), Some("table"), Some("picture")] {
            let mut given = json!({ "chart": chart, "table": { "cells": [["A"]] }, "picture": { "path": "a.png" } });
            match kind {
                Some("table") => drop(given.as_object_mut().unwrap().remove("picture")),
                Some("picture") => drop(given.as_object_mut().unwrap().remove("table")),
                _ => given = json!({ "chart": chart }),
            }
            if let Some(kind) = kind {
                given["kind"] = json!(kind);
            }
            let refused = DrawingOp::parse("drawing.insert", &given).unwrap_err();
            assert_eq!((refused.code, refused.message.as_str()), ("invalid", "`chart` is for `kind: \"chart\"`"), "{given}");
        }
        let own = [
            json!({ "kind": "chart", "chart": chart }),
            json!({ "kind": "chart" }),
            json!({ "kind": "picture", "picture": { "path": "a.png" } }),
            json!({ "kind": "table", "table": { "cells": [["A"]] } }),
        ];
        let looks = [
            ("text", json!("Hi")),
            ("warp", json!("textInflate")),
            ("geometry", json!({ "preset": "ellipse" })),
            ("geometry", json!({ "preset": "rect", "adjust": { "adj": 0.2 } })),
            ("geometry", json!({ "preset": "rect", "paths": [{ "width": 1, "height": 1, "d": "M0 0L1 1" }] })),
            ("fill", json!({ "none": true })),
            ("stroke", json!({ "width": 2 })),
            ("effects", json!({ "softEdge": 4 })),
        ];
        for given in &own {
            // The rectangle every described object reads with is no look of its own.
            for geometry in [json!({ "preset": "rect" }), json!({ "preset": "rect", "adjust": {} })] {
                let mut described = given.clone();
                described["geometry"] = geometry;
                assert!(matches!(DrawingOp::parse("drawing.insert", &described), Ok(DrawingOp::Insert(_))), "{described}");
            }
            for (member, value) in &looks {
                let mut more = given.clone();
                more[*member] = value.clone();
                let refused = DrawingOp::parse("drawing.insert", &more).unwrap_err();
                assert_eq!((refused.code, refused.property.as_deref()), ("unsupported", Some(*member)), "{more}: {}", refused.message);
                assert!(refused.message.contains(&format!("takes no `{member}`")), "{}", refused.message);
            }
        }
        let said = |kind: &str, member: &str| {
            let mut given = own.iter().find(|o| o["kind"] == kind).cloned().unwrap();
            given[member] = json!("Sales");
            DrawingOp::parse("drawing.insert", &given).unwrap_err().message
        };
        assert!(said("chart", "text").contains("`chart.title`"));
        assert!(said("picture", "text").contains("`picture.description`"));
        assert!(said("table", "text").contains("`table.cells`"));
    }

    /// A chart is inserted as `drawing.describe` reads it: its axes with their `kind` and
    /// `position`, renumbered for the new chart, and an axis without `majorGridlines` has none.
    /// Insert, describe, insert the description, describe: the same.
    #[test]
    fn a_described_chart_inserts_as_it_was_described() {
        let frame = json!({ "x": 0, "y": 0, "width": 300, "height": 200 });
        let inserted = |chart: Value| -> Value {
            let op = DrawingOp::parse("drawing.insert", &json!({ "kind": "chart", "frame": frame, "chart": chart }))
                .unwrap_or_else(|error| panic!("{}", error.message));
            let DrawingOp::Insert(o) = op else { panic!("an insert") };
            serde_json::to_value(o.chart.unwrap_or_else(|| panic!("a chart"))).unwrap()
        };
        for kind in ["column", "bar", "scatter"] {
            let first = inserted(json!({ "kind": kind, "categories": ["Q1", "Q2"], "series": [{ "name": "East", "values": [1, 2] }],
                "axes": [{ "id": 1, "title": "Quarter", "majorGridlines": null }, { "id": 2, "title": "Sales", "majorGridlines": null }] }));
            assert!(first["axes"].as_array().is_some_and(|axes| axes.iter().all(|axis| axis.get("majorGridlines").is_none())), "{first}");
            let mut elsewhere = first.clone();
            // The same description read from a chart whose axes a file numbered otherwise.
            elsewhere["axes"][0]["id"] = json!(500);
            elsewhere["axes"][1]["id"] = json!(501);
            assert_eq!(inserted(first.clone()), first, "{kind}: the description inserts as it was described");
            assert_eq!(inserted(elsewhere), first, "{kind}: by kind and position, whatever ids it had");
        }
        // Gridlines take a stroke as `office.Stroke` stores it, and read back as written.
        let styled = inserted(json!({ "kind": "column", "axes": [{ "id": 2, "majorGridlines": { "color": { "rgb": "#D9D9D9" }, "width": 0.75 } }] }));
        let value_axis = styled["axes"].as_array().and_then(|axes| axes.iter().find(|axis| axis["id"] == 2)).cloned().unwrap_or_default();
        assert_eq!(value_axis["majorGridlines"]["width"], json!(0.75), "{styled}");
        assert_eq!(inserted(styled.clone()), styled, "a styled gridline inserts as described");
        assert!(DrawingOp::parse("drawing.insert", &json!({ "kind": "chart", "chart": { "axes": [{ "id": 2, "majorGridlines": true }] } })).is_err());
        // An axis without its id or its place: the refusal says a new chart's ids.
        let refused = DrawingOp::parse(
            "drawing.insert",
            &json!({ "kind": "chart", "frame": frame, "chart": { "kind": "column", "axes": [{ "title": "Sales" }] } }),
        )
        .err()
        .map(|error| error.message)
        .unwrap_or_default();
        assert!(refused.contains("1, the category axis") && refused.contains("2, the value axis"), "{refused}");
        let mut chart = crate::chart::ChartSpec::sample(crate::chart::ChartKind::Column);
        let change =
            crate::chart::ChartChange::parse(&json!({ "axes": [{ "id": 1, "kind": "value" }] })).unwrap_or_else(|error| panic!("{}", error.message));
        assert!(change.apply(&mut chart).is_err(), "axis 1 of a column chart is the category axis");
    }

    /// A picture's alternative text is changed by `drawing.format`, in the member describe reads;
    /// its image is not, and an object that is no picture refuses it.
    #[test]
    fn a_pictures_description_is_formatted() {
        let mut o = DrawingObject {
            id: "p".into(),
            kind: ObjectKind::Picture,
            picture: Some(model::PictureSpec { media: Some("media:7".into()), description: Some("Logo".into()), ..Default::default() }),
            ..Default::default()
        };
        DrawingOp::parse("drawing.format", &json!({ "ids": ["p"], "picture": { "description": "Company logo" } })).unwrap().apply(&mut o).unwrap();
        assert_eq!(o.picture.as_ref().and_then(|p| p.description.as_deref()), Some("Company logo"));
        assert!(DrawingOp::parse("drawing.format", &json!({ "ids": ["p"], "picture": { "path": "b.png" } })).is_err());
        let mut shape = DrawingObject { id: "s".into(), ..Default::default() };
        let op = DrawingOp::parse("drawing.format", &json!({ "ids": ["s"], "picture": { "description": "x" } })).unwrap();
        assert_eq!(op.apply(&mut shape).unwrap_err().code, "unsupported");
        // The refusal says what the object is and how the kit's own command for it is found.
        let mut chart = DrawingObject { id: "c".into(), kind: ObjectKind::Chart, ..Default::default() };
        let refused = op.apply(&mut chart).unwrap_err().message;
        assert!(refused.contains("`chart`") && refused.contains("search the commands for `alternative text`"), "{refused}");
    }

    /// A paragraph is written in full through `drawing.text`, in the stored words: indents,
    /// spacing, a bullet or a number and its level; what it does not name, or a value out of
    /// range, is refused, never dropped.
    #[test]
    fn a_paragraph_is_written_in_full_through_drawing_text() {
        let paragraph = json!({
            "align": "left", "indentLeft": 18.0, "indentRight": 6.0, "indentFirstLine": -18.0,
            "lineSpacing": 1.25, "spaceBefore": { "points": 6.0 }, "spaceAfter": { "auto": true },
            "bullet": { "kind": "numbered", "scheme": "arabicPeriod", "startAt": 3 }, "level": 1,
            "runs": [{ "text": "Third" }]
        });
        let op = DrawingOp::parse("drawing.text", &json!({ "ids": ["a"], "text": { "paragraphs": [paragraph.clone()] } }))
            .unwrap_or_else(|error| panic!("{}", error.message));
        let DrawingOp::Text { body, .. } = op else { panic!("a text change") };
        let p = &body.paragraphs[0];
        assert_eq!((p.indent_left, p.indent_right, p.indent_first_line, p.level), (Some(18.0), Some(6.0), Some(-18.0), Some(1)));
        assert_eq!(
            (p.line_spacing, p.space_before, p.space_after),
            (Some(model::Spacing::Lines { value: 1.25 }), Some(model::Spacing::Points { value: 6.0 }), Some(model::Spacing::Auto))
        );
        assert_eq!(serde_json::to_value(p).unwrap(), paragraph, "described as written");
        let stored = crate::stored::TextBody::try_from(&body).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(model::TextBody::try_from(&stored).map(|back| back.paragraphs).ok(), Some(body.paragraphs.clone()), "stored and described back");
        for (refused, why) in [
            (json!({ "runs": [], "spacing": 2 }), "an unknown member"),
            (json!({ "runs": [], "lineSpacing": { "auto": true } }), "a line spacing is never automatic"),
            (json!({ "runs": [], "level": 9 }), "levels are 0 to 8"),
            (json!({ "runs": [], "indentLeft": 5000 }), "an indent out of range"),
            (json!({ "runs": [], "bullet": { "kind": "numbered", "scheme": "roman" } }), "an unknown numbering style"),
        ] {
            let error = DrawingOp::parse("drawing.text", &json!({ "ids": ["a"], "text": { "paragraphs": [refused] } })).err();
            assert_eq!(error.map(|error| error.code), Some("invalid"), "{why}");
        }
    }

    /// A picture is a drawing object: inserted from a workspace file (`picture: {path}`),
    /// described by its media id and inserted again as described; one with both or neither is refused.
    #[test]
    fn a_picture_is_inserted_from_a_file_and_described_by_its_media() {
        let op = DrawingOp::parse(
            "drawing.insert",
            &json!({ "kind": "picture", "frame": { "x": 0, "y": 0, "width": 200, "height": 100 }, "picture": { "path": "art/logo.png", "description": "Logo" } }),
        )
        .unwrap_or_else(|error| panic!("{}", error.message));
        let DrawingOp::Insert(o) = op else { panic!("an insert") };
        assert_eq!((o.kind, o.picture.as_ref().and_then(|p| p.path.as_deref())), (ObjectKind::Picture, Some("art/logo.png")));
        let described = DrawingObject {
            kind: ObjectKind::Picture,
            picture: Some(model::PictureSpec { media: Some("media:7".into()), description: Some("Logo".into()), ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(serde_json::to_value(&described).unwrap()["picture"], json!({ "media": "media:7", "description": "Logo" }));
        // What describe gives inserts as it reads: a copy of the picture already in the document.
        let again =
            DrawingOp::parse("drawing.insert", &json!({ "kind": "picture", "picture": serde_json::to_value(&described).unwrap()["picture"] }))
                .unwrap();
        let DrawingOp::Insert(copy) = again else { panic!("an insert") };
        assert_eq!(copy.picture.as_ref().and_then(|p| p.media.as_deref()), Some("media:7"));
        for bad in [
            json!({ "kind": "picture" }),
            json!({ "kind": "picture", "picture": { "media": "media:7", "path": "a.png" } }),
            json!({ "kind": "picture", "picture": { "path": "a.png", "data": "AAA" } }),
            json!({ "picture": { "path": "a.png" } }),
        ] {
            assert!(DrawingOp::parse("drawing.insert", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn transform_by_and_set() {
        let mut o = DrawingObject { id: "7".into(), frame: Xfrm::new(0.0, 0.0, 10.0, 10.0), ..Default::default() };
        DrawingOp::parse("drawing.transform", &json!({ "ids": [7], "dx": 5, "dy": -2, "rotateBy": 450, "flipH": true }))
            .unwrap()
            .apply(&mut o)
            .unwrap();
        assert_eq!((o.frame.x, o.frame.y, o.frame.rotation, o.frame.flip_h), (5.0, -2.0, 90.0, true));
        let set = DrawingOp::parse("drawing.transform", &json!({ "ids": ["7"], "frame": { "x": 1, "y": 2, "width": 3, "height": 4 } })).unwrap();
        set.apply(&mut o).unwrap();
        assert_eq!(o.frame, Xfrm::new(1.0, 2.0, 3.0, 4.0));
        assert!(DrawingOp::parse("drawing.transform", &json!({ "ids": ["1", "2"], "frame": { "x": 1, "y": 2, "width": 3, "height": 4 } })).is_err());
        let several = DrawingOp::parse("drawing.transform", &json!({ "ids": ["1", "2", "3"], "frame": { "x": 1, "y": 2, "width": 3, "height": 4 } }));
        let message = several.err().map(|error| error.message).unwrap_or_default();
        assert!(message.contains("exactly one id") && message.contains("names 3") && message.contains("`dx`/`dy`"), "{message}");
        assert!(DrawingOp::parse("drawing.transform", &json!({ "ids": [] })).is_err());
        assert!(DrawingOp::parse("drawing.transform", &json!({ "ids": ["1"], "dx": "far" })).is_err());
        let far = DrawingOp::parse("drawing.transform", &json!({ "ids": ["7"], "dx": MAX_LENGTH })).unwrap();
        assert_eq!(far.apply(&mut o).unwrap_err().code, "invalid");
        // A frame in part sets what it gives and keeps the rest: resized in place.
        let resized = DrawingOp::parse("drawing.transform", &json!({ "ids": ["7"], "frame": { "width": 30, "height": 40 } })).unwrap();
        resized.apply(&mut o).unwrap();
        assert_eq!(o.frame, Xfrm::new(1.0, 2.0, 30.0, 40.0));
        for bad in
            [json!({ "frame": {} }), json!({ "frame": { "width": "wide" } }), json!({ "frame": { "depth": 3 } }), json!({ "frame": { "width": -1 } })]
        {
            let mut given = bad.clone();
            given["id"] = json!("7");
            let refused = DrawingOp::parse("drawing.transform", &given).and_then(|op| op.apply(&mut o));
            assert!(refused.is_err(), "{bad}");
        }
    }

    #[test]
    fn format_merges_the_stroke() {
        let mut o = DrawingObject {
            id: "1".into(),
            stroke: Some(Stroke { width: Some(2.0), color: Some(Color::theme(crate::model::SchemeSlot::Accent1)), ..Default::default() }),
            ..Default::default()
        };
        DrawingOp::parse("drawing.format", &json!({ "ids": ["1"], "stroke": { "color": { "rgb": "#000000" } } })).unwrap().apply(&mut o).unwrap();
        let s = o.stroke.clone().unwrap();
        assert_eq!((s.width, s.color), (Some(2.0), Some(Color::rgb(Rgb(0, 0, 0)))));
        DrawingOp::parse("drawing.format", &json!({ "ids": ["1"], "stroke": { "none": true }, "fill": { "none": true } }))
            .unwrap()
            .apply(&mut o)
            .unwrap();
        assert!(o.stroke.unwrap().none);
        assert_eq!(o.fill, Some(Fill::None));
        assert!(DrawingOp::parse("drawing.format", &json!({ "ids": ["1"] })).is_err());
        // Effects: a member given changes, one left out stays, null removes.
        let mut o = DrawingObject { id: "1".into(), ..Default::default() };
        DrawingOp::parse(
            "drawing.format",
            &json!({ "ids": ["1"], "effects": { "shadow": { "color": { "rgb": "#000000", "alpha": 0.4 } }, "glow": { "color": { "rgb": "#5645D4" }, "size": 6 } } }),
        )
        .unwrap()
        .apply(&mut o)
        .unwrap();
        let e = o.effects.clone().unwrap();
        assert_eq!((e.shadow.as_ref().map(|s| (s.blur, s.distance, s.angle)), e.glow.as_ref().map(|g| g.size)), (Some((4.0, 3.0, 45.0)), Some(6.0)));
        DrawingOp::parse("drawing.format", &json!({ "ids": ["1"], "effects": { "shadow": null } })).unwrap().apply(&mut o).unwrap();
        assert!(o.effects.as_ref().is_some_and(|e| e.shadow.is_none() && e.glow.is_some()));
        DrawingOp::parse("drawing.format", &json!({ "ids": ["1"], "effects": { "glow": null } })).unwrap().apply(&mut o).unwrap();
        assert_eq!(o.effects, None);
        assert!(
            DrawingOp::parse("drawing.format", &json!({ "ids": ["1"], "effects": { "shadow": { "color": { "rgb": "#000000" }, "blur": 900 } } }))
                .is_err()
        );
        assert!(DrawingOp::parse("drawing.format", &json!({ "ids": ["1"], "stroke": { "dash": "wavy" } })).is_err());
    }

    #[test]
    fn text_from_plain_text_or_paragraphs() {
        let op = DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "text": "a\nb" })).unwrap();
        let DrawingOp::Text { body, .. } = &op else { panic!() };
        assert_eq!(body.paragraphs.len(), 2);
        let op = DrawingOp::parse(
            "drawing.text",
            &json!({ "ids": ["1"], "text": { "paragraphs": [{ "align": "right", "runs": [{ "text": "x", "fontSize": 30 }] }] } }),
        )
        .unwrap();
        let DrawingOp::Text { body, .. } = &op else { panic!() };
        assert_eq!(body.paragraphs[0].runs[0].font_size, Some(30.0));
        assert!(
            DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "text": { "paragraphs": [{ "runs": [{ "text": "x", "fontSize": 0 }] }] } }))
                .is_err()
        );
        // The old member names are refused, not ignored.
        assert!(
            DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "text": { "paragraphs": [{ "runs": [{ "text": "x", "size": 30 }] }] } }))
                .is_err()
        );
        assert!(DrawingOp::parse("drawing.text", &json!({ "text": "x" })).is_err());
    }

    #[test]
    fn warps_are_set_kept_and_removed() {
        let mut o = DrawingObject { id: "1".into(), text: Some(TextBody::plain("Art text")), ..Default::default() };
        DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "warp": "textArchUp" })).unwrap().apply(&mut o).unwrap();
        let t = o.text.clone().unwrap();
        assert_eq!((t.text().as_str(), t.warp.unwrap().preset.as_str()), ("Art text", "textArchUp"));
        // New text keeps the warp.
        DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "text": "Kition" })).unwrap().apply(&mut o).unwrap();
        assert_eq!(o.text.as_ref().unwrap().warp.as_ref().unwrap().preset, "textArchUp");
        let op = json!({ "ids": ["1"], "warp": { "preset": "textWave1", "adjust": { "adj1": 12500 } } });
        DrawingOp::parse("drawing.text", &op).unwrap().apply(&mut o).unwrap();
        assert_eq!(o.text.as_ref().unwrap().warp.as_ref().unwrap().adjust["adj1"], 12500.0);
        DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "warp": null })).unwrap().apply(&mut o).unwrap();
        assert_eq!((o.text.as_ref().unwrap().warp.clone(), o.text.as_ref().unwrap().text()), (None, "Kition".into()));
        let e = DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "warp": "textSpiral" })).unwrap_err();
        assert_eq!(e.property.as_deref(), Some("warp"));
        let ins = DrawingOp::parse("drawing.insert", &json!({ "kind": "textBox", "text": "Hi", "warp": "textInflate" })).unwrap();
        assert!(matches!(ins, DrawingOp::Insert(o) if o.text.as_ref().unwrap().warp.as_ref().unwrap().preset == "textInflate"));
        let inside = json!({ "kind": "textBox", "text": { "paragraphs": [{ "runs": [{ "text": "Hi" }] }], "warp": "textInflate" } });
        let ins = DrawingOp::parse("drawing.insert", &inside).unwrap();
        assert!(matches!(ins, DrawingOp::Insert(o) if o.text.as_ref().unwrap().warp.as_ref().unwrap().preset == "textInflate"));
    }

    /// A fraction given as a guide value is refused with the value to write: a file keeps whole
    /// numbers, so 0.2 was answered as done and was 0 once saved.
    #[test]
    fn a_fraction_is_no_guide_value() {
        let shape = |adjust: Value| json!({ "kind": "shape", "geometry": { "preset": "roundRect", "adjust": adjust } });
        for (given, name, right) in [
            (json!({ "adj": 0.2 }), "adj", "20000"),
            (json!({ "adj1": 50000, "adj2": -0.125 }), "adj2", "-12500"),
            (json!({ "adj": 0.99999 }), "adj", "99999"),
        ] {
            let refused = DrawingOp::parse("drawing.insert", &shape(given.clone())).unwrap_err();
            assert_eq!(refused.code, "invalid", "{given}");
            assert!(refused.message.contains(&format!("{{\"{name}\": {right}}}")), "{}", refused.message);
            let format = json!({ "ids": ["1"], "geometry": { "preset": "roundRect", "adjust": given } });
            assert_eq!(DrawingOp::parse("drawing.format", &format).unwrap_err().message, refused.message);
        }
        let warp = json!({ "ids": ["1"], "warp": { "preset": "textWave1", "adjust": { "adj1": 0.125 } } });
        assert!(DrawingOp::parse("drawing.text", &warp).unwrap_err().message.contains("{\"adj1\": 12500}"));
        // A fraction too small to be a guide value is refused without one to write.
        let none = DrawingOp::parse("drawing.insert", &shape(json!({ "adj": 0.000001 }))).unwrap_err();
        assert!(none.message.contains("no fraction") && !none.message.contains("{\"adj\""), "{}", none.message);
        // Whole numbers, 0 and 1 too, and what a dragged handle gives are guide values.
        for given in [json!({ "adj": 0 }), json!({ "adj": 1 }), json!({ "adj": -20833 }), json!({ "adj": 16666.5 })] {
            assert!(DrawingOp::parse("drawing.insert", &shape(given.clone())).is_ok(), "{given}");
        }
    }

    /// `drawing.text {id, text}` with a text object without `paragraphs` lays the text out and
    /// keeps the paragraphs.
    #[test]
    fn a_text_object_without_paragraphs_lays_the_text_out_and_keeps_it() {
        let mut o = DrawingObject {
            id: "1".into(),
            text: Some(TextBody { warp: Some(model::Warp { preset: "textArchUp".into(), ..Default::default() }), ..TextBody::plain("Kept") }),
            ..Default::default()
        };
        let op = DrawingOp::parse(
            "drawing.text",
            &json!({ "ids": [1], "text": { "verticalAlign": "center", "insets": { "left": 0, "top": 0, "right": 0, "bottom": 0 }, "wrap": false } }),
        )
        .unwrap();
        op.apply(&mut o).unwrap();
        let t = o.text.clone().unwrap();
        assert_eq!((t.text().as_str(), t.vertical_align, t.insets, t.wrap), ("Kept", model::VerticalAlign::Center, [0.0; 4], false));
        assert_eq!(t.warp.unwrap().preset, "textArchUp", "the warp stays too");
        let none = DrawingOp::parse("drawing.text", &json!({ "ids": ["1"] })).unwrap_err();
        assert_eq!(none.message, "give `text` or `warp`");
        // `body` is not a parameter: it is refused with the forms `text` takes, not read.
        let body = DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "body": { "verticalAlign": "center" } })).unwrap_err();
        assert_eq!(body.message, "give `text` or `warp`");
        let warped = DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "text": { "warp": "textWave1" } })).unwrap();
        warped.apply(&mut o).unwrap();
        let t = o.text.clone().unwrap();
        assert_eq!((t.text().as_str(), t.vertical_align, t.warp.unwrap().preset.as_str()), ("Kept", model::VerticalAlign::Center, "textWave1"));
        let e = DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "text": { "verticalAlign": "middle" } })).unwrap_err();
        assert!(e.message.starts_with("`text.verticalAlign` is \"middle\": ") && e.message.contains("one of top, center, bottom"), "{}", e.message);
    }

    /// `text` accepts the text object returned by `drawing.describe`.
    #[test]
    fn text_takes_the_text_object_describe_gives() {
        let given = json!({ "kind": "textBox", "text": {
            "paragraphs": [{ "runs": [{ "text": "Q3 review", "fontSize": 48, "bold": true, "color": { "rgb": "#FFFFFF" } }] }],
            "verticalAlign": "bottom",
        } });
        let DrawingOp::Insert(o) = DrawingOp::parse("drawing.insert", &given).unwrap() else { panic!() };
        let t = o.text.unwrap();
        assert_eq!((t.text().as_str(), t.vertical_align, t.paragraphs[0].runs[0].font_size), ("Q3 review", model::VerticalAlign::Bottom, Some(48.0)));
        let mut o = DrawingObject { id: "1".into(), text: Some(TextBody::plain("old")), ..Default::default() };
        DrawingOp::parse(
            "drawing.text",
            &json!({ "ids": ["1"], "text": { "paragraphs": [{ "runs": [{ "text": "new" }] }], "verticalAlign": "center" } }),
        )
        .unwrap()
        .apply(&mut o)
        .unwrap();
        let t = o.text.unwrap();
        assert_eq!((t.text().as_str(), t.vertical_align), ("new", model::VerticalAlign::Center));
        for wrong in [json!({ "text": "Kition" }), json!(["Kition"]), json!(7)] {
            let e = DrawingOp::parse("drawing.insert", &json!({ "kind": "textBox", "text": wrong })).unwrap_err();
            assert!(e.message.starts_with("`text` is the text object") && e.message.contains("{paragraphs?: [{runs: [{text"), "{}", e.message);
            assert!(!e.message.contains("string"), "no form a kit may refuse: {}", e.message);
        }
    }

    /// An invalid font value names the run and the field's place in the error.
    #[test]
    fn a_wrong_run_field_is_named() {
        let run = json!({ "runs": [{ "text": "Title", "fontFamily": { "fontSize": 48, "bold": true, "name": "Calibri" } }] });
        let e = DrawingOp::parse("drawing.insert", &json!({ "kind": "textBox", "text": { "paragraphs": [run] } })).unwrap_err();
        assert!(
            e.message.starts_with("`text.paragraphs[0].runs[0].fontFamily` is ") && e.message.contains("fields of the run itself"),
            "{}",
            e.message
        );
        let e = DrawingOp::parse(
            "drawing.text",
            &json!({ "ids": ["1"], "text": { "paragraphs": [{ "runs": [{ "text": "a" }] }, { "runs": [{ "text": "b", "fontSize": "big" }] }] } }),
        )
        .unwrap_err();
        assert!(e.message.starts_with("`text.paragraphs[1].runs[0].fontSize` is \"big\": a number of points"), "{}", e.message);
        // A boolean underline names the member, what was given and the words it takes.
        let e =
            DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "text": { "paragraphs": [{ "runs": [{ "text": "a", "underline": true }] }] } }))
                .unwrap_err();
        assert!(
            e.message.starts_with("`text.paragraphs[0].runs[0].underline` is true: one of the words ") && e.message.contains("double"),
            "{}",
            e.message
        );
        // An array of insets names the member and the one form, and offers no plain text.
        let e = DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "text": { "insets": [1, 2, 3, 4], "paragraphs": [] } })).unwrap_err();
        assert!(e.message.starts_with("`text.insets` is [1,2,3,4]: four sides by name") && !e.message.contains("string"), "{}", e.message);
        let e =
            DrawingOp::parse("drawing.transform", &json!({ "ids": ["a"], "frame": { "x": "left", "y": 0, "width": 1, "height": 1 } })).unwrap_err();
        assert!(e.message.starts_with("`frame.x` is \"left\": a number of points"), "{}", e.message);
    }

    /// `drawing.insert` takes the text only as `text`: `paragraphs` is refused, naming `text`.
    #[test]
    fn insert_takes_paragraphs_only_in_text() {
        let e = DrawingOp::parse("drawing.insert", &json!({ "kind": "textBox", "paragraphs": [{ "runs": [{ "text": "a" }] }] })).unwrap_err();
        assert_eq!(e.code, "invalid");
        assert!(
            e.message.starts_with("drawing.insert has no `paragraphs`: give the paragraphs in `text`; `text` is the text object"),
            "{}",
            e.message
        );
    }

    /// `drawing.text` takes the text only as `text` too, with the same refusal as `drawing.insert`.
    #[test]
    fn drawing_text_takes_paragraphs_only_in_text() {
        let given = json!({ "ids": ["1"], "paragraphs": [{ "runs": [{ "text": "a" }] }] });
        let e = DrawingOp::parse("drawing.text", &given).unwrap_err();
        assert_eq!(e.code, "invalid");
        let insert = DrawingOp::parse("drawing.insert", &json!({ "paragraphs": given["paragraphs"] })).unwrap_err();
        assert_eq!(e.message, insert.message.replacen("drawing.insert", "drawing.text", 1));
        assert!(e.message.starts_with("drawing.text has no `paragraphs`: give the paragraphs in `text`; `text` is the text object"), "{}", e.message);
    }

    /// Every colour of the drawing commands is a colour object: a string is refused with the
    /// object it stands for, in a fill, a gradient stop, a stroke, a shadow, a glow and a run.
    #[test]
    fn colour_parameters_take_only_the_colour_object() {
        let refused = |command: &str, p: Value| DrawingOp::parse(command, &p).unwrap_err().message;
        let cases = [
            (
                "drawing.insert",
                json!({ "fill": "#FF0000" }),
                "fill: a colour is an object, not the string `\"#FF0000\"`: write {\"rgb\": \"#FF0000\"}",
            ),
            ("drawing.insert", json!({ "fill": "none" }), "fill is an object, not the string `\"none\"`: write {\"none\": true}"),
            (
                "drawing.insert",
                json!({ "fill": { "color": "accent1" } }),
                "fill colour: a colour is an object, not the string `\"accent1\"`: write {\"theme\": \"accent1\"}",
            ),
            (
                "drawing.format",
                json!({ "ids": ["1"], "fill": { "gradient": { "stops": [{ "position": 0, "color": "#000000" }, { "position": 1, "color": { "rgb": "#FFFFFF" } }] } } }),
                "fill colour: a colour is an object, not the string `\"#000000\"`",
            ),
            ("drawing.format", json!({ "ids": ["1"], "stroke": { "color": "#000000" } }), "stroke color: a colour is an object"),
            ("drawing.format", json!({ "ids": ["1"], "effects": { "shadow": { "color": "#000000" } } }), "a shadow's colour: a colour is an object"),
            ("drawing.insert", json!({ "effects": { "glow": { "color": "#000000" } } }), "a glow's colour: a colour is an object"),
            (
                "drawing.text",
                json!({ "ids": ["1"], "text": { "paragraphs": [{ "runs": [{ "text": "a", "color": "#FFFFFF" }] }] } }),
                "text.paragraphs[0].runs[0].color: a colour is an object, not the string `\"#FFFFFF\"`: write {\"rgb\": \"#FFFFFF\"}",
            ),
        ];
        for (command, p, start) in cases {
            let message = refused(command, p.clone());
            assert!(message.starts_with(start), "{command} {p}: {message}");
            assert!(message.contains(model::COLOUR_FORMS) || message.contains("{none: true}"), "{message}");
        }
        // The same colours as objects are taken.
        let given = json!({ "fill": { "color": { "theme": "accent1" } }, "stroke": { "color": { "rgb": "#000000", "alpha": 0.5 } },
            "text": { "paragraphs": [{ "runs": [{ "text": "a", "color": { "rgb": "#FFFFFF" } }] }] } });
        let DrawingOp::Insert(o) = DrawingOp::parse("drawing.insert", &given).unwrap() else { panic!() };
        assert_eq!(o.fill, Some(Fill::Solid(Color::theme(crate::model::SchemeSlot::Accent1))));
        assert_eq!(o.text.unwrap().paragraphs[0].runs[0].color, Some(Color::rgb(Rgb(255, 255, 255))));
    }

    /// `drawing.insert` takes the `effects` `drawing.describe` gives: an object described and
    /// inserted again has the same shadow and glow.
    #[test]
    fn insert_takes_the_effects_describe_gives() {
        let mut o = DrawingObject { id: "1".into(), ..Default::default() };
        let effects = json!({ "shadow": { "color": { "rgb": "#000000", "alpha": 0.4 }, "blur": 6, "distance": 2, "angle": 90 }, "glow": { "color": { "rgb": "#5645D4" }, "size": 6 } });
        DrawingOp::parse("drawing.format", &json!({ "ids": ["1"], "effects": effects })).unwrap().apply(&mut o).unwrap();
        let described = serde_json::to_value(&o).unwrap();
        let DrawingOp::Insert(again) = DrawingOp::parse("drawing.insert", &json!({ "effects": described["effects"] })).unwrap() else { panic!() };
        assert_eq!(again.effects, o.effects);
        assert!(again.effects.as_ref().is_some_and(|e| e.shadow.is_some() && e.glow.is_some()));
        let DrawingOp::Insert(plain) = DrawingOp::parse("drawing.insert", &json!({ "effects": { "shadow": null } })).unwrap() else { panic!() };
        assert_eq!(plain.effects, None, "no effect given is none");
        assert!(DrawingOp::parse("drawing.insert", &json!({ "effects": { "glow": { "color": { "rgb": "#000000" }, "size": 900 } } })).is_err());
        assert!(DrawingOp::parse("drawing.insert", &json!({ "effects": "shadow" })).is_err());
    }

    #[test]
    fn plain_text_keeps_the_body_layout() {
        let mut o = DrawingObject {
            id: "1".into(),
            text: Some(TextBody { insets: [0.0; 4], vertical_align: model::VerticalAlign::Bottom, ..TextBody::plain("old") }),
            ..Default::default()
        };
        DrawingOp::parse("drawing.text", &json!({ "ids": ["1"], "text": "new" })).unwrap().apply(&mut o).unwrap();
        let t = o.text.clone().unwrap();
        assert_eq!((t.text().as_str(), t.insets, t.vertical_align), ("new", [0.0; 4], model::VerticalAlign::Bottom));
        let laid_out = json!({ "ids": ["1"], "text": { "paragraphs": [{ "runs": [{ "text": "x" }] }], "verticalAlign": "center" } });
        DrawingOp::parse("drawing.text", &laid_out).unwrap().apply(&mut o).unwrap();
        assert_eq!(o.text.unwrap().vertical_align, model::VerticalAlign::Center);
    }

    #[test]
    fn errors_report_code_and_property() {
        let e = DrawingError::unsupported("placement.wrap", "this kit has no wrap");
        assert_eq!(e.to_value(), json!({ "code": "unsupported", "message": "this kit has no wrap", "data": { "property": "placement.wrap" } }));
    }

    #[test]
    fn some_words_of_a_text_are_linked_by_their_runs_link() {
        let runs = json!([
            { "text": "See " },
            { "text": "the site", "link": { "kind": "url", "url": "https://example.com", "tooltip": "Example" } },
            { "text": " or ", "link": { "kind": "slide", "slide": "slide:257" } }
        ]);
        let op = DrawingOp::parse("drawing.text", &json!({ "ids": ["a"], "text": { "paragraphs": [{ "runs": runs }] } }))
            .unwrap_or_else(|error| panic!("{}", error.message));
        let DrawingOp::Text { body, .. } = op else { panic!("a text change") };
        let link = body.paragraphs[0].runs[1].link.as_ref().map(|link| (&link.action, link.tooltip.as_str()));
        assert_eq!(link, Some((&crate::stored::Action::Url { url: "https://example.com".into() }, "Example")));
        assert!(body.paragraphs[0].runs[0].link.is_none(), "only the words linked");
        let stored = crate::stored::TextBody::try_from(&body).unwrap_or_else(|error| panic!("{error}"));
        assert!(stored.paragraphs[0].runs[1].props.link.is_some(), "stored on the run");
        let back = model::TextBody::try_from(&stored).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(back.paragraphs, body.paragraphs, "described as written");
        assert_eq!(serde_json::to_value(&back.paragraphs[0].runs).unwrap(), runs, "read back in the stored form");
        let wrong = json!({ "ids": ["a"], "text": { "paragraphs": [{ "runs": [{ "text": "x", "link": { "kind": "slide", "slide": "3" } }] }] } });
        assert!(DrawingOp::parse("drawing.text", &wrong).is_err(), "a slide is named by its part id");
    }

    /// A chart's text takes the run marks other text takes, where a chart holds them: `text:
    /// {fontSize?, color?, fontFamily?, bold?}`, as the stored chart's `text` holds them; taken on
    /// insert, changed member by member by `drawing.chart`, described back and written to the
    /// chart part's text properties. A table's text size is its `textSize` (points).
    #[test]
    fn a_chart_and_a_table_take_their_text() {
        let text = json!({ "fontSize": 14, "color": { "theme": "text1" }, "fontFamily": "Inter", "bold": true });
        let DrawingOp::Insert(chart) = DrawingOp::parse("drawing.insert", &json!({ "kind": "chart", "chart": { "text": text } })).unwrap() else {
            panic!()
        };
        let spec = chart.chart.unwrap();
        let theme_text = Color::theme(crate::model::SchemeSlot::Text1);
        assert_eq!(
            spec.text,
            crate::chart::ChartTextSpec {
                font_size: Some(14.0),
                color: Some(theme_text.clone()),
                font_family: Some("Inter".into()),
                bold: Some(true)
            }
        );
        assert_eq!(
            serde_json::to_value(&spec).unwrap()["text"],
            json!({ "fontSize": 14.0, "color": { "theme": "text1" }, "fontFamily": "Inter", "bold": true }),
            "described as written"
        );
        let stored = crate::stored::Chart::try_from(&spec).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((stored.text.props.font_size, stored.text.props.bold), (Some(14.0), Some(true)), "the stored chart's text");
        assert_eq!(crate::chart::ChartSpec::try_from(&stored).map(|back| back.text).ok(), Some(spec.text.clone()), "described back");
        let part = crate::chart::codec::write(&spec);
        assert!(
            part.contains(r#"<a:defRPr sz="1400" b="1"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="Inter"/></a:defRPr>"#),
            "{part}"
        );
        assert_eq!(crate::chart::codec::read(&part).map(|read| read.text).ok(), Some(spec.text.clone()), "read from the part");
        // `drawing.chart` changes the members it is given and keeps the others; a member's null
        // is the kit's own.
        let mut changed = spec.clone();
        crate::chart::ChartChange::parse(&json!({ "text": { "fontSize": 18, "color": { "rgb": "#1E3A8A" }, "fontFamily": null } }))
            .unwrap()
            .apply(&mut changed)
            .unwrap();
        assert_eq!((changed.text.font_size, changed.text.font_family.as_deref(), changed.text.bold), (Some(18.0), None, Some(true)));
        let patched = crate::chart::codec::patch(&part, &changed).unwrap_or_else(|error| panic!("{error:?}"));
        assert_eq!(crate::chart::codec::read(&patched).map(|read| read.text).ok(), Some(changed.text.clone()), "patched in the part");
        crate::chart::ChartChange::parse(&json!({ "text": null })).unwrap().apply(&mut changed).unwrap();
        assert!(changed.text.is_default(), "null: the kit's own text");
        let cleared = crate::chart::codec::patch(&patched, &changed).unwrap();
        assert!(crate::chart::codec::read(&cleared).is_ok_and(|read| read.text.is_default()), "{cleared}");
        for wrong in [
            json!({ "fontSize": 0 }),
            json!({ "fontSize": 500 }),
            json!({ "fontSize": "14pt" }),
            json!({ "italic": true }),
            json!({ "color": "#1E3A8A" }),
            json!(14),
        ] {
            assert!(DrawingOp::parse("drawing.chart", &json!({ "ids": ["c"], "text": wrong })).is_err(), "{wrong}");
        }
        let error = DrawingOp::parse("drawing.chart", &json!({ "ids": ["c"], "text": { "italic": true } })).err().map(|error| error.message);
        assert!(error.as_deref().is_some_and(|message| message.contains("fontSize, color, fontFamily, bold")), "{error:?}");

        let DrawingOp::Insert(table) =
            DrawingOp::parse("drawing.insert", &json!({ "kind": "table", "table": { "cells": [["A"]], "textSize": 16 } })).unwrap()
        else {
            panic!()
        };
        let table = table.table.unwrap();
        assert_eq!(table.text_size, Some(16.0));
        assert_eq!(serde_json::to_value(&table).unwrap()["textSize"], 16.0, "described as written");
        let wrong = json!({ "kind": "table", "table": { "cells": [["A"]], "textSize": 0 } });
        assert!(DrawingOp::parse("drawing.insert", &wrong).is_err());
    }

    /// `drawing.text {ids, cell, text}` sets a table cell's text: the members a cell holds are
    /// taken, each one it cannot hold is refused by name with the reason, and the parameter's
    /// line says which is which.
    #[test]
    fn a_table_cells_text_takes_what_a_cell_holds() {
        let given = json!({ "ids": ["t"], "cell": { "row": 1, "column": 0 }, "text": {
            "paragraphs": [{ "runs": [{ "text": "East", "bold": true }] }],
            "insets": { "left": 6, "top": 3, "right": 6, "bottom": 3 }, "verticalAlign": "center"
        } });
        let op = DrawingOp::parse("drawing.text", &given).unwrap_or_else(|error| panic!("{}", error.message));
        let DrawingOp::Text { cell, body, layout, .. } = &op else { panic!("a text change") };
        assert_eq!(*cell, Some(crate::table::CellAt { row: 1, column: 0 }));
        assert!(*layout && body.vertical_align == model::VerticalAlign::Center && body.insets == [6.0, 3.0, 6.0, 3.0], "{body:?}");
        let mut table = DrawingObject {
            id: "t".into(),
            kind: ObjectKind::Table,
            table: Some(crate::table::TableSpec::parse(&json!({ "cells": [["Region"], [""]] })).unwrap()),
            ..Default::default()
        };
        op.apply(&mut table).unwrap();
        assert_eq!(table.table.as_ref().map(|t| t.cells[1][0].as_str()), Some("East"));
        let mut shape = DrawingObject { id: "s".into(), ..Default::default() };
        assert_eq!(op.apply(&mut shape).unwrap_err().code, "unsupported", "a cell is a table's");
        let outside = DrawingOp::parse("drawing.text", &json!({ "ids": ["t"], "cell": { "row": 5, "column": 0 }, "text": "x" })).unwrap();
        assert!(outside.apply(&mut table).unwrap_err().message.contains("2 rows and 1 columns"));
        for (member, value) in
            [("autofit", json!({ "kind": "shrink" })), ("wrap", json!(false)), ("columns", json!(2)), ("warp", json!("textArchUp"))]
        {
            let refused = DrawingOp::parse(
                "drawing.text",
                &json!({ "ids": ["t"], "cell": { "row": 0, "column": 0 }, "text": { member: value, "paragraphs": [] } }),
            );
            let message = refused.err().map(|error| error.message).unwrap_or_default();
            assert!(
                message.contains(&format!("no `{member}`")) && message.contains("paragraphs, insets, verticalAlign, textDirection"),
                "{member}: {message}"
            );
        }
        assert!(DrawingOp::parse("drawing.text", &json!({ "ids": ["t"], "cell": [1, 0], "text": "x" })).is_err(), "a cell by name");
        // The parameter's line says what `text` takes in a cell and what it does not.
        let (_, _, line) =
            PARAMETER_LIMITS.iter().find(|(command, param, _)| *command == "drawing.text" && *param == "cell").copied().unwrap_or_default();
        assert!(CELL_TEXT_MEMBERS.iter().all(|member| line.contains(member)), "{line}");
        assert!(NOT_IN_A_CELL.iter().filter(|(member, _)| *member != "columnSpacing").all(|(member, _)| line.contains(member)), "{line}");
    }

    /// `drawing.text {ids, cells}` writes the words of a whole table in one step: a text for each
    /// cell it has, no fewer and no more.
    #[test]
    fn a_whole_tables_words_are_written_in_one_step() {
        let mut table = DrawingObject {
            id: "t".into(),
            kind: ObjectKind::Table,
            table: Some(crate::table::TableSpec::parse(&json!({ "cells": [["Region", "Sales"], ["", ""]] })).unwrap()),
            ..Default::default()
        };
        let parse = |given: Value| DrawingOp::parse("drawing.text", &given);
        let op = parse(json!({ "ids": ["t"], "cells": [["Region", "Boats"], ["East", "12"]] })).unwrap();
        assert_eq!(op.ids(), ["t"]);
        op.apply(&mut table).unwrap();
        assert_eq!(table.table.as_ref().unwrap().cells, [["Region", "Boats"], ["East", "12"]]);
        let mut shape = DrawingObject { id: "s".into(), ..Default::default() };
        assert_eq!(op.apply(&mut shape).unwrap_err().code, "unsupported", "a shape has no cells");
        for (cells, says) in [
            (json!([["Region", "Boats"]]), "`cells` has 1 rows, and table t has 2 rows and 2 columns"),
            (json!([["Region", "Boats"], ["East"]]), "`cells[1]` has 1 texts, and table t has 2 rows and 2 columns"),
        ] {
            let message = parse(json!({ "ids": ["t"], "cells": cells })).unwrap().apply(&mut table).unwrap_err().message;
            assert!(message.contains(says), "{message}");
        }
        for (given, says) in [
            (json!({ "ids": ["t"], "cells": [["a", null]] }), "`cells[0][1]` is null: an empty cell is \"\""),
            (json!({ "ids": ["t"], "cells": [["a", 12]] }), "`cells[0][1]` is 12: a cell's text is a string"),
            (json!({ "ids": ["t"], "cells": ["a"] }), "`cells[0]` is \"a\""),
            (json!({ "ids": ["t"], "cells": [] }), "`cells` is a table's texts"),
            (json!({ "ids": ["t", "u"], "cells": [["a"]] }), "`ids` names that table alone"),
            (json!({ "ids": ["t"], "cells": [["a"]], "cell": { "row": 0, "column": 0 } }), "goes without `cell`"),
            (json!({ "ids": ["t"], "cells": [["a"]], "text": { "paragraphs": [] } }), "goes without `text`"),
        ] {
            let message = parse(given).unwrap_err().message;
            assert!(message.contains(says), "{message}");
        }
    }

    #[test]
    fn charts_insert_from_a_sample_and_change_by_drawing_chart() {
        let DrawingOp::Insert(o) =
            DrawingOp::parse("drawing.insert", &json!({ "kind": "chart", "chart": { "kind": "pie", "title": "Share" } })).unwrap()
        else {
            panic!()
        };
        let c = o.chart.unwrap();
        assert_eq!((c.kind.clone(), c.title.as_deref(), c.series.len()), (crate::chart::ChartKind::Pie, Some("Share"), 1));
        let DrawingOp::Insert(plain) = DrawingOp::parse("drawing.insert", &json!({ "kind": "chart" })).unwrap() else { panic!() };
        assert_eq!(plain.chart.unwrap().series.len(), 2);
        let op = DrawingOp::parse("drawing.chart", &json!({ "ids": ["c1"], "categories": ["A"], "legend": null })).unwrap();
        assert_eq!(op.ids(), ["c1"]);
        let mut o = DrawingObject { id: "c1".into(), kind: ObjectKind::Chart, chart: Some(c), ..Default::default() };
        op.apply(&mut o).unwrap();
        let c = o.chart.as_ref().unwrap();
        assert_eq!((c.categories.len(), c.series[0].values.len(), c.legend), (1, 1, None));
        let mut shape = DrawingObject { id: "s".into(), ..Default::default() };
        assert_eq!(op.apply(&mut shape).unwrap_err().code, "unsupported");
        assert_eq!(DrawingOp::parse("drawing.chart", &json!({ "ids": ["a", "b"], "title": "x" })).unwrap().ids(), ["a", "b"]);
        assert!(DrawingOp::parse("drawing.chart", &json!({ "id": "a", "title": "x" })).is_err());
        assert!(DrawingOp::parse("drawing.insert", &json!({ "kind": "chart", "chart": { "kind": "funnel" } })).is_err());
    }
}
