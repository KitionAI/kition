// Copied from kition-sdk crates/kition-office-core/src/smartart/layout.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A smart graphic's drawing laid out again for a frame of another size, by the graphic's layout
//! definition (`dgm:layoutDef`; ECMA-376 Part 1, 21.4.2).
//!
//! The data model holds the tree of presentation points the definition was last run to
//! (`presParOf` connections). Each point names its layout node, and each shape of the drawing names
//! its point. So nothing is generated here: from the frame down, each point takes the algorithm and
//! the constraints of its layout node, and each shape goes to its point's new box.
//!
//! `lin`, `composite` and `pyra` place their boxes by the constraints. `cycle`, `hierRoot` and
//! `hierChild` size their boxes and gaps by one length, so a frame of another size changes nothing
//! but the scale: the drawing's own arrangement is made as large as the frame and the constraints
//! allow.
//!
//! A definition is followed only when it gives the stored drawing for the frame the drawing was made
//! for ([`arrange`]). A box sized by its text, a box a person moved, a connector routed by its
//! own rules and every part of a definition not known here give no layout, and the caller scales the
//! stored drawing.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;

use super::{int, turned_box};
use crate::xml::Xml;

/// Most points of a data model laid out.
const MAX_POINTS: usize = 10_000;
/// Deepest nesting followed, of a definition's elements and of its layout nodes.
const MAX_DEPTH: usize = 128;
/// Most points looked at for one graphic.
const MAX_WORK: usize = 20_000_000;
/// Passes over the constraints, which may refer to sizes given after them.
const PASSES: usize = 6;
/// How far a box may be from the drawing's, as a share of the frame's longer side: the sizes in a
/// drawing were found in steps.
const TOLERANCE: f64 = 0.005;

/// A shape of the stored drawing: the presentation point it shows, its box before its turn
/// (`[x, y, w, h]`) and its turn in degrees.
pub(super) struct Stored<'a> {
    pub id: Option<&'a str>,
    pub rect: [f64; 4],
    pub rot: f64,
}

impl Stored<'_> {
    /// The box the shape covers as it lies.
    fn seen(&self) -> [f64; 4] {
        turned_box(self.rect, self.rot)
    }
}

/// Where a shape goes: its box before its turn, and the adjust value its trapezoid takes when it
/// is a level of a pyramid.
#[derive(Clone, Copy, Debug)]
pub(super) struct Placed {
    pub rect: [f64; 4],
    pub taper: Option<f64>,
}

/// Boxes for the shapes of a drawing in a `frame` of another size, in their order, by the layout
/// definition and the data model; `made` is the size the drawing was made for, when it tells it.
/// `None` when the drawing is not what the definition gives for the frame it was made for, or was
/// made for this one, and when the definition holds something not laid out here.
pub(super) fn arrange<'a, E: Xml>(
    layout: &'a E,
    data: &'a E,
    stored: &'a [Stored<'a>],
    made: Option<[f64; 2]>,
    frame: [f64; 2],
) -> Option<Vec<Placed>> {
    let graphic = Graphic::read(layout, data, stored)?;
    let laid = graphic.lay_out(frame)?;
    if made.is_none() && graphic.is_drawing(&laid, frame) {
        return None;
    }
    // A drawing that does not tell its frame's size only shows where its shapes end: the frame is
    // as much larger than them as the drawing's middle says, or ends with them.
    let [x, y, w, h] = bounds(stored.iter().map(Stored::seen))?;
    let (right, bottom) = (x + w, y + h);
    let shown = [[x + right, y + bottom], [right, bottom], [x + right, bottom], [right, y + bottom]];
    let gives_drawing = |size: [f64; 2]| graphic.lay_out(size).is_some_and(|placed| graphic.is_drawing(&placed, size));
    made.into_iter().chain(shown).any(gives_drawing).then_some(laid)
}

/// The box around boxes.
fn bounds(boxes: impl Iterator<Item = [f64; 4]>) -> Option<[f64; 4]> {
    let [x0, y0, x1, y1] =
        boxes.map(|[x, y, w, h]| [x, y, x + w, y + h]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
    Some([x0, y0, x1 - x0, y1 - y0])
}

/// The sizes given to parts, by constraint type (21.4.7.21). One that depends on the size of a text,
/// or is given in a unit of its own, is NaN: not known here.
type Sizes<'a> = HashMap<(usize, &'a str), f64>;

/// The constraint types of one axis: a box's edges, middle and size, and what is added to each.
struct Axis {
    start: &'static str,
    end: &'static str,
    middle: &'static str,
    size: &'static str,
    offsets: [&'static str; 4],
}

static ACROSS: Axis = Axis { start: "l", end: "r", middle: "ctrX", size: "w", offsets: ["lOff", "rOff", "ctrXOff", "wOff"] };
static DOWN: Axis = Axis { start: "t", end: "b", middle: "ctrY", size: "h", offsets: ["tOff", "bOff", "ctrYOff", "hOff"] };

impl Axis {
    /// The axis an edge or a middle is on.
    fn of(kind: &str) -> Option<&'static Axis> {
        match kind {
            "l" | "r" | "ctrX" => Some(&ACROSS),
            "t" | "b" | "ctrY" => Some(&DOWN),
            _ => None,
        }
    }

    /// Where a part starts on the axis and how long it is, from what is given of its edges, middle
    /// and size; `whole` is the size of one given none.
    fn span(&self, sizes: &Sizes<'_>, part: usize, whole: Option<f64>) -> Option<(f64, f64)> {
        let get = |kind: &'static str| sizes.get(&(part, kind)).copied();
        let [start_off, end_off, middle_off, size_off] = self.offsets.map(|o| get(o).unwrap_or(0.0));
        let (start, end) = (get(self.start), get(self.end));
        let between = start.zip(end).map(|(start, end)| end - start);
        let size = get(self.size).or(between).or(whole)? + size_off;
        let at = match (start, end, get(self.middle)) {
            (Some(start), _, _) => start + start_off,
            (None, Some(end), _) => end + end_off - size,
            (None, None, Some(middle)) => middle + middle_off - size / 2.0,
            (None, None, None) => 0.0,
        };
        Some((at, size))
    }
}

/// A size of `from` that a constraint of `part` refers to: an edge or a middle follows from the
/// others.
fn referred(sizes: &Sizes<'_>, part: usize, from: usize, kind: &str) -> Option<f64> {
    if from != part
        && let Some(axis) = Axis::of(kind)
        && let Some((at, size)) = axis.span(sizes, from, None)
    {
        return Some(if kind == axis.start {
            at
        } else if kind == axis.end {
            at + size
        } else {
            at + size / 2.0
        });
    }
    sizes.get(&(from, kind)).copied()
}

/// The share of the spare room before a content aligned so; in the middle unless told otherwise.
fn share(align: Option<&str>) -> f64 {
    match align {
        Some("l" | "t" | "none") => 0.0,
        Some("r" | "b") => 1.0,
        _ => 0.5,
    }
}

/// `w` × `h` with its larger side cut to the aspect ratio of a composite (`ar`, width to height).
fn cut(w: f64, h: f64, aspect: Option<f64>) -> (f64, f64) {
    match aspect {
        Some(aspect) => (w.min(h * aspect), h.min(w / aspect)),
        None => (w, h),
    }
}

/// Whether a person moved, sized or turned what a point shows (the `cust` attributes of its
/// `dgm:prSet`); text of its own (`custT`) leaves the boxes where they are.
fn moved_by_hand<E: Xml>(point: &E) -> bool {
    let Some(set) = point.qchild("dgm:prSet") else { return false };
    let given = |name: &str, whole: bool| {
        set.qattr(name).is_some_and(|v| !matches!(v, "" | "0" | "0%" | "false") && !(whole && matches!(v, "100000" | "100%")))
    };
    ["custScaleX", "custScaleY", "custRadScaleRad"].iter().any(|name| given(name, true))
        || [
            "custAng",
            "custFlipHor",
            "custFlipVert",
            "custSzX",
            "custSzY",
            "custLinFactX",
            "custLinFactY",
            "custLinFactNeighborX",
            "custLinFactNeighborY",
            "custRadScaleInc",
        ]
        .iter()
        .any(|name| given(name, false))
}

/// The layout nodes of a definition by their names; `None` for a name two of them have.
fn named<'a, E: Xml>(e: &'a E, depth: usize, out: &mut HashMap<&'a str, Option<&'a E>>) {
    if depth > MAX_DEPTH {
        return;
    }
    for c in e.qels() {
        if c.qname() == "dgm:layoutNode" {
            out.entry(c.qattr("name").unwrap_or("")).and_modify(|twice| *twice = None).or_insert(Some(c));
        }
        named(c, depth + 1, out);
    }
}

/// The items of an attribute that is a list.
fn list<'a, E: Xml>(e: &'a E, name: &str) -> Vec<&'a str> {
    e.qattr(name).unwrap_or("").split_whitespace().collect()
}

/// A point of the data model: its type, and its place in the tree of what the graphic shows, where
/// each point comes between its transitions.
struct Point<'a> {
    kind: &'a str,
    parent: Option<usize>,
    children: Vec<usize>,
    depth: usize,
}

/// A presentation point, with what its layout node says for it.
struct Part<'a, E> {
    name: &'a str,
    definition: &'a E,
    parent: Option<usize>,
    children: Vec<usize>,
    /// The parts under part `i` are `i + 1..end`.
    end: usize,
    /// The data point it is for.
    of: Option<usize>,
    /// The shape of the drawing it is drawn as.
    shape: Option<usize>,
    /// Where its variables are given: with the data (`dgm:presLayoutVars`), else by the definition.
    variables: [Option<&'a E>; 2],
    says: Says<'a, E>,
    /// The constraints on itself by its own sizes, which hold wherever it is placed.
    own: Vec<&'a E>,
}

/// What a layout node says for one presentation point, its choices made.
struct Says<'a, E> {
    algorithm: &'a str,
    params: Vec<(&'a str, &'a str)>,
    constraints: Vec<&'a E>,
}

impl<E> Says<'_, E> {
    fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    /// The aspect ratio a composite is cut to.
    fn aspect(&self) -> Option<f64> {
        let given = self.param("ar").filter(|_| self.algorithm == "composite")?;
        given.trim().parse::<f64>().ok().filter(|ar| ar.is_finite() && *ar > 0.0)
    }
}

struct Graphic<'a, E> {
    points: Vec<Point<'a>>,
    /// The presentation points, the root first, each before what is under it.
    parts: Vec<Part<'a, E>>,
    stored: &'a [Stored<'a>],
    work: Cell<usize>,
}

impl<'a, E: Xml> Graphic<'a, E> {
    /// The graphic of a data model and its layout definition; `None` when they do not belong
    /// together, or the drawing shows something else.
    fn read(layout: &'a E, data: &'a E, stored: &'a [Stored<'a>]) -> Option<Graphic<'a, E>> {
        let mut points: Vec<Point<'a>> = Vec::new();
        let mut elements: Vec<&'a E> = Vec::new();
        let mut by_id: HashMap<&'a str, usize> = HashMap::new();
        for e in data.qchild("dgm:ptLst")?.qchildren("dgm:pt") {
            if points.len() >= MAX_POINTS || moved_by_hand(e) || by_id.insert(e.qattr("modelId")?, points.len()).is_some() {
                return None;
            }
            points.push(Point { kind: e.qattr("type").unwrap_or("node"), parent: None, children: Vec::new(), depth: 0 });
            elements.push(e);
        }
        let find = |link: &'a E, end: &str| link.qattr(end).and_then(|id| by_id.get(id)).copied();
        let mut links: Vec<(i64, &'a E)> =
            data.qchild("dgm:cxnLst")?.qchildren("dgm:cxn").map(|link| (link.qattr("srcOrd").and_then(int).unwrap_or(0), link)).collect();
        links.sort_by_key(|(order, _)| *order);
        let mut shown: Vec<Vec<usize>> = vec![Vec::new(); points.len()];
        let mut inside = vec![false; points.len()];
        for (_, link) in links {
            let Some(from) = find(link, "srcId") else { continue };
            match link.qattr("type").unwrap_or("parOf") {
                "parOf" => {
                    for end in ["parTransId", "destId", "sibTransId"] {
                        if let Some(to) = find(link, end).filter(|to| *to != from && points[*to].parent.is_none()) {
                            points[to].parent = Some(from);
                            points[from].children.push(to);
                        }
                    }
                }
                "presParOf" => {
                    if let Some(to) = find(link, "destId") {
                        if inside[to] {
                            return None;
                        }
                        inside[to] = true;
                        shown[from].push(to);
                    }
                }
                _ => {}
            }
        }
        // From the points without a parent down; one never reached is in a loop.
        let mut reached: Vec<usize> = (0..points.len()).filter(|i| points[*i].parent.is_none()).collect();
        let mut next = 0;
        while let Some(at) = reached.get(next).copied() {
            next += 1;
            for child in points[at].children.clone() {
                points[child].depth = points[at].depth + 1;
                reached.push(child);
            }
        }
        if reached.len() != points.len() {
            return None;
        }
        let mut shapes: HashMap<&str, usize> = HashMap::new();
        for (i, shape) in stored.iter().enumerate() {
            if shapes.insert(shape.id?, i).is_some() {
                return None;
            }
        }
        let mut definitions = HashMap::new();
        named(layout, 0, &mut definitions);
        let mut roots = (0..points.len()).filter(|i| points[*i].kind == "pres" && !inside[*i]);
        let root = roots.next().filter(|_| roots.next().is_none())?;
        let mut parts: Vec<Part<'a, E>> = Vec::new();
        let mut waiting: Vec<(usize, Option<usize>)> = vec![(root, None)];
        while let Some((point, parent)) = waiting.pop() {
            let set = elements[point].qchild("dgm:prSet")?;
            let name = set.qattr("presName").unwrap_or("");
            let definition: &'a E = definitions.get(name).copied().flatten()?;
            let index = parts.len();
            if let Some(parent) = parent {
                parts[parent].children.push(index);
            }
            parts.push(Part {
                name,
                definition,
                parent,
                children: Vec::new(),
                end: index + 1,
                of: set.qattr("presAssocID").and_then(|id| by_id.get(id)).copied(),
                shape: elements[point].qattr("modelId").and_then(|id| shapes.remove(id)),
                variables: [set.qchild("dgm:presLayoutVars"), definition.qchild("dgm:varLst")],
                says: Says { algorithm: "", params: Vec::new(), constraints: Vec::new() },
                own: Vec::new(),
            });
            waiting.extend(shown[point].iter().rev().map(|child| (*child, Some(index))));
        }
        if !shapes.is_empty() {
            return None;
        }
        for i in (0..parts.len()).rev() {
            if let Some(last) = parts[i].children.last().copied() {
                parts[i].end = parts[last].end;
            }
        }
        let mut graphic = Graphic { points, parts, stored, work: Cell::new(0) };
        for i in 0..graphic.parts.len() {
            let mut says = Says { algorithm: "", params: Vec::new(), constraints: Vec::new() };
            graphic.choose(i, graphic.parts[i].definition, 0, &mut says)?;
            let itself = |c: &E, name: &str| matches!(c.qattr(name), None | Some("" | "self"));
            graphic.parts[i].own = says.constraints.iter().copied().filter(|c| itself(c, "for") && itself(c, "refFor")).collect();
            graphic.parts[i].says = says;
        }
        Some(graphic)
    }

    fn spend(&self, points: usize) -> Option<()> {
        let spent = self.work.get().saturating_add(points);
        self.work.set(spent);
        (spent <= MAX_WORK).then_some(())
    }

    /// The parts under a part, in reading order.
    fn under(&self, part: usize) -> Range<usize> {
        part + 1..self.parts[part].end
    }

    fn algorithm(&self, part: usize) -> &str {
        self.parts[part].says.algorithm
    }

    /// Collects what a layout node (or a branch of it) says for a part, making its choices.
    fn choose(&self, part: usize, e: &'a E, depth: usize, says: &mut Says<'a, E>) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        for c in e.qels() {
            self.spend(1)?;
            match c.qname() {
                "dgm:alg" => {
                    says.algorithm = c.qattr("type")?;
                    says.params = c.qchildren("dgm:param").filter_map(|p| Some((p.qattr("type")?, p.qattr("val")?))).collect();
                }
                "dgm:constrLst" => {
                    says.constraints.extend(c.qchildren("dgm:constr"));
                    self.spend(says.constraints.len())?;
                }
                "dgm:choose" => {
                    for branch in c.qels() {
                        let taken = match branch.qname() {
                            "dgm:if" => self.holds(part, branch)?,
                            other => other == "dgm:else",
                        };
                        if taken {
                            self.choose(part, branch, depth + 1, says)?;
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        Some(())
    }

    /// Whether the condition of a `dgm:if` (21.4.2.15) holds for a part; `None` for a condition not
    /// known here.
    fn holds(&self, part: usize, e: &E) -> Option<bool> {
        let (op, value) = (e.qattr("op").unwrap_or("equ"), e.qattr("val")?);
        let function = e.qattr("func")?;
        if function == "var" {
            let equal = self.variable(part, e.qattr("arg")?)? == value;
            return match op {
                "equ" => Some(equal),
                "neq" => Some(!equal),
                _ => None,
            };
        }
        let of = self.parts[part].of?;
        let point = &self.points[of];
        let found = match function {
            "cnt" => self.select(of, e)?.len(),
            "depth" => point.depth,
            "maxDepth" => {
                let depth = |i: usize| self.points[i].depth;
                self.select(of, e)?.into_iter().map(|(from, to)| depth(to).saturating_sub(depth(from))).max().unwrap_or(0)
            }
            "pos" | "revPos" | "posEven" | "posOdd" => {
                let mut peers = self.points[point.parent?].children.clone();
                peers.retain(|p| self.points[*p].kind == point.kind);
                let at = peers.iter().position(|p| *p == of)? + 1;
                match function {
                    "pos" => at,
                    "revPos" => peers.len() + 1 - at,
                    "posEven" => usize::from(at.is_multiple_of(2)),
                    _ => usize::from(!at.is_multiple_of(2)),
                }
            }
            _ => return None,
        };
        let (found, value) = (i64::try_from(found).ok()?, int(value)?);
        match op {
            "equ" => Some(found == value),
            "neq" => Some(found != value),
            "gt" => Some(found > value),
            "lt" => Some(found < value),
            "gte" => Some(found >= value),
            "lte" => Some(found <= value),
            _ => None,
        }
    }

    /// A variable of the layout (21.4.7.64) at a part: its own, else that of the nearest part above.
    fn variable(&self, part: usize, name: &str) -> Option<&'a str> {
        let (element, unset) = match name {
            "dir" => ("dgm:dir", "norm"),
            "hierBranch" => ("dgm:hierBranch", "std"),
            _ => return None,
        };
        let mut at = Some(part);
        while let Some(i) = at {
            if let Some(given) = self.parts[i].variables.into_iter().flatten().find_map(|v| v.qchild(element)) {
                return Some(given.qattr("val").unwrap_or(unset));
            }
            at = self.parts[i].parent;
        }
        Some(unset)
    }

    /// The data points the axes of an element lead to (21.4.7.6), each with the point its last step
    /// went from.
    fn select(&self, from: usize, e: &E) -> Option<Vec<(usize, usize)>> {
        let [axes, kinds, starts, counts, steps] = ["axis", "ptType", "st", "cnt", "step"].map(|name| list(e, name));
        let number = |given: &[&str], i: usize, unset: i64| given.get(i).map_or(Some(unset), |v| int(v)).and_then(|v| usize::try_from(v).ok());
        let mut found = vec![(from, from)];
        for (i, axis) in axes.iter().enumerate() {
            let (start, count, step) = (number(&starts, i, 1)?, number(&counts, i, 0)?, number(&steps, i, 1)?);
            let kind = kinds.get(i).copied().unwrap_or("all");
            let most = if count == 0 { usize::MAX } else { count };
            let mut next = Vec::new();
            for (_, at) in found {
                let along = self.along(at, axis)?;
                self.spend(along.len() + 1)?;
                let chosen = along.into_iter().filter(|p| self.is(*p, kind)).skip(start.saturating_sub(1)).step_by(step.max(1)).take(most);
                next.extend(chosen.map(|p| (at, p)));
            }
            found = next;
        }
        Some(if axes.is_empty() { Vec::new() } else { found })
    }

    /// The data points on an axis from a point, in order.
    fn along(&self, from: usize, axis: &str) -> Option<Vec<usize>> {
        let point = &self.points[from];
        Some(match axis {
            "self" => vec![from],
            "ch" => point.children.clone(),
            "des" | "desOrSelf" => {
                let mut out = Vec::new();
                let mut waiting = vec![from];
                while let Some(at) = waiting.pop() {
                    if at != from || axis == "desOrSelf" {
                        out.push(at);
                    }
                    waiting.extend(self.points[at].children.iter().rev());
                }
                out
            }
            "par" => point.parent.into_iter().collect(),
            "ancst" | "ancstOrSelf" => {
                let above = std::iter::successors(Some(from), |at| self.points[*at].parent);
                above.skip(usize::from(axis == "ancst")).collect()
            }
            "root" => vec![self.points.iter().position(|p| p.kind == "doc")?],
            "followSib" | "precedSib" => {
                let peers = point.parent.map_or(&[][..], |p| self.points[p].children.as_slice());
                let at = peers.iter().position(|p| *p == from).unwrap_or(0);
                if axis == "precedSib" { peers[..at].to_vec() } else { peers.iter().skip(at + 1).copied().collect() }
            }
            "none" => Vec::new(),
            _ => return None,
        })
    }

    /// Whether a data point is of a type (21.4.7.27).
    fn is(&self, point: usize, kind: &str) -> bool {
        let own = self.points[point].kind;
        match kind {
            "" | "all" => true,
            "node" => matches!(own, "node" | "asst"),
            "norm" | "nonAsst" => own == "node",
            "nonNorm" => own != "node",
            _ => own == kind,
        }
    }

    /// The parts a constraint is for, or refers to.
    fn related(&self, part: usize, c: &E, reference: bool) -> Option<Vec<usize>> {
        let names = if reference { ["refFor", "refForName", "refPtType"] } else { ["for", "forName", "ptType"] };
        let [to, name, kind] = names.map(|a| c.qattr(a).unwrap_or(""));
        let all: Vec<usize> = match to {
            "" | "self" => return Some(vec![part]),
            "ch" => self.parts[part].children.clone(),
            "des" => self.under(part).collect(),
            _ => return Some(Vec::new()),
        };
        self.spend(all.len() + 1)?;
        let shows = |p: &Part<'a, E>| kind.is_empty() || p.of.is_some_and(|of| self.is(of, kind));
        Some(all.into_iter().filter(|p| (name.is_empty() || self.parts[*p].name == name) && shows(&self.parts[*p])).collect())
    }

    /// Applies constraints of a part (21.4.2.8) in their order, leaving the `fixed` sizes.
    fn apply(&self, part: usize, constraints: &[&'a E], fixed: &Sizes<'a>, sizes: &mut Sizes<'a>) -> Option<()> {
        for c in constraints.iter().copied() {
            self.spend(1)?;
            // What sizes the text and its margins moves no box.
            let Some(kind) = c.qattr("type").filter(|k| !k.ends_with("FontSz") && !k.ends_with("Marg")) else { continue };
            let targets = self.related(part, c, false)?;
            if targets.is_empty() {
                continue;
            }
            let op = c.qattr("op").unwrap_or("none");
            let (value, bare) = match c.qattr("refType").filter(|r| !matches!(*r, "" | "none")) {
                Some(r) if r.ends_with("FontSz") => (f64::NAN, false),
                Some(r) => {
                    let from = self.related(part, c, true)?;
                    let Some(size) = from.into_iter().find_map(|from| referred(sizes, part, from, r)) else { continue };
                    let factor = c.qattr("fact").and_then(|f| f.trim().parse::<f64>().ok()).filter(|f| f.is_finite());
                    (size * factor.unwrap_or(1.0), false)
                }
                None => match c.qattr("val").filter(|v| !v.is_empty()) {
                    // Its targets are of one size, whichever that is.
                    None if op == "equ" => continue,
                    None => (0.0, true),
                    Some(v) => match v.trim().parse::<f64>() {
                        Ok(x) if x == 0.0 || matches!(kind, "alignOff" | "pyraAcctRatio") => (x, false),
                        _ => (f64::NAN, false),
                    },
                },
            };
            for to in targets {
                let old = sizes.get(&(to, kind)).copied();
                // One without a value gives nothing to a part that has one.
                if fixed.contains_key(&(to, kind)) || bare && old.is_some() {
                    continue;
                }
                let new = match (op, old) {
                    ("lte" | "gte", Some(old)) if old.is_nan() || value.is_nan() => f64::NAN,
                    ("lte", Some(old)) => old.min(value),
                    ("gte", Some(old)) => old.max(value),
                    _ => value,
                };
                sizes.insert((to, kind), new);
            }
        }
        Some(())
    }

    /// The sizes of what is under a part `w` × `h` large, by its constraints and their own, beside
    /// those the parts above it gave (`given`); the `fixed` ones stay. `None` when they do not settle.
    fn sizes(&self, part: usize, [w, h]: [f64; 2], given: &Sizes<'a>, fixed: &Sizes<'a>) -> Option<Sizes<'a>> {
        let mut sizes = given.clone();
        sizes.extend(fixed.iter().map(|(key, size)| (*key, *size)));
        for (kind, size) in [("l", 0.0), ("t", 0.0), ("w", w), ("h", h), ("r", w), ("b", h), ("ctrX", w / 2.0), ("ctrY", h / 2.0)] {
            sizes.insert((part, kind), size);
        }
        for _ in 0..PASSES {
            let before = sizes.clone();
            self.spend(before.len())?;
            self.apply(part, &self.parts[part].says.constraints, fixed, &mut sizes)?;
            for p in self.under(part) {
                self.apply(p, &self.parts[p].own, fixed, &mut sizes)?;
            }
            if sizes.len() == before.len() && sizes.iter().all(|(key, size)| before.get(key).is_some_and(|old| same(*old, *size))) {
                return Some(sizes);
            }
        }
        None
    }

    /// Whether the boxes laid out in a frame of a size are those of the stored drawing.
    fn is_drawing(&self, placed: &[Placed], size: [f64; 2]) -> bool {
        let near = TOLERANCE * size[0].max(size[1]);
        placed.iter().zip(self.stored).all(|(placed, stored)| {
            let ([x, y, w, h], [sx, sy, sw, sh]) = (turned_box(placed.rect, stored.rot), stored.seen());
            [x - sx, y - sy, x + w - sx - sw, y + h - sy - sh].iter().all(|off| off.abs() <= near)
        })
    }

    /// Boxes for the drawing's shapes in a frame of a size, in their order.
    fn lay_out(&self, [w, h]: [f64; 2]) -> Option<Vec<Placed>> {
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return None;
        }
        let mut out = vec![None; self.stored.len()];
        self.place(0, [0.0, 0.0, w, h], &Given { sizes: &Sizes::new(), fixed_shape: false, depth: 0 }, &mut out)?;
        out.into_iter().collect()
    }

    /// Places a part in its box, then what is under it by its algorithm.
    fn place(&self, part: usize, rect: [f64; 4], given: &Given<'_, 'a>, out: &mut [Option<Placed>]) -> Option<()> {
        if given.depth > MAX_DEPTH || !rect.iter().all(|v| v.is_finite()) {
            return None;
        }
        if let Some(shape) = self.parts[part].shape {
            let (rot, [_, _, w, h]) = (self.stored[shape].rot, self.stored[shape].seen());
            // No room left for it is no place for it.
            if rot % 90.0 != 0.0 || rect[2] < 0.0 || rect[3] < 0.0 || rect[2] == 0.0 && w > 1.0 || rect[3] == 0.0 && h > 1.0 {
                return None;
            }
            out[shape] = Some(Placed { rect: turned_box(rect, rot), taper: None });
        }
        if !self.under(part).any(|p| self.parts[p].shape.is_some()) {
            return Some(());
        }
        if rect[2] <= 0.0 || rect[3] <= 0.0 {
            return None;
        }
        match self.algorithm(part) {
            "lin" => self.line(part, rect, given, out),
            "composite" => self.composite(part, rect, given, out),
            "cycle" | "hierChild" | "hierRoot" => self.scale(part, rect, given, out),
            "pyra" => self.pyramid(part, rect, out),
            _ => None,
        }
    }

    /// `composite`: each box where the constraints put it, all of them aligned in the part's box.
    fn composite(&self, part: usize, rect: [f64; 4], given: &Given<'_, 'a>, out: &mut [Option<Placed>]) -> Option<()> {
        let says = &self.parts[part].says;
        let (w, h) = cut(rect[2], rect[3], says.aspect());
        let sizes = self.sizes(part, [w, h], given.sizes, &Sizes::new())?;
        let children = &self.parts[part].children;
        let mut boxes = Vec::with_capacity(children.len());
        for child in children {
            let ((x, w), (y, h)) = (ACROSS.span(&sizes, *child, Some(w))?, DOWN.span(&sizes, *child, Some(h))?);
            boxes.push([x, y, w, h]);
        }
        // Not known sizes have no bounds.
        if !boxes.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        let all = bounds(boxes.iter().copied())?;
        let shift = |align: Option<&str>, room: f64, cut: f64, start: f64, size: f64| match align {
            Some("none") => (room - cut) / 2.0,
            align => (room - size) * share(align) - start,
        };
        let dx = rect[0] + shift(says.param("horzAlign"), rect[2], w, all[0], all[2]);
        let dy = rect[1] + shift(says.param("vertAlign"), rect[3], h, all[1], all[3]);
        let below = Given { sizes: &sizes, fixed_shape: given.fixed_shape || says.aspect().is_some(), depth: given.depth + 1 };
        for (child, [x, y, w, h]) in children.iter().zip(boxes) {
            self.place(*child, [x + dx, y + dy, w, h], &below, out)?;
        }
        Some(())
    }

    /// `lin`: the boxes one after another, made shorter together when the part's box has no room for
    /// them, none higher than it.
    fn line(&self, part: usize, rect: [f64; 4], given: &Given<'_, 'a>, out: &mut [Option<Placed>]) -> Option<()> {
        let says = &self.parts[part].says;
        let children = &self.parts[part].children;
        let direction = says.param("linDir").unwrap_or("fromL");
        let across = match direction {
            "fromL" | "fromR" => true,
            "fromT" | "fromB" => false,
            _ => return None,
        };
        // Along the line and beside it.
        let (along, beside) = if across { ("w", "h") } else { ("h", "w") };
        let (room, side) = if across { (rect[2], rect[3]) } else { (rect[3], rect[2]) };
        let size = |sizes: &Sizes<'a>, child: usize, kind: &'static str, whole: f64| {
            let unset = if self.algorithm(child) == "sp" { 0.0 } else { whole };
            sizes.get(&(child, kind)).copied().unwrap_or(unset)
        };
        let frame = [rect[2], rect[3]];
        let mut sizes = self.sizes(part, frame, given.sizes, &Sizes::new())?;
        let mut lengths: Vec<f64> = children.iter().map(|child| size(&sizes, *child, along, room)).collect();
        let total: f64 = lengths.iter().sum();
        if total > room {
            let shrink = room / total;
            let mut fixed = Sizes::new();
            for (child, length) in children.iter().zip(&mut lengths) {
                *length *= shrink;
                fixed.insert((*child, along), *length);
                if says.param("fallback") == Some("2D") {
                    fixed.insert((*child, beside), size(&sizes, *child, beside, side) * shrink);
                }
            }
            sizes = self.sizes(part, frame, given.sizes, &fixed)?;
        }
        let mut boxes = Vec::with_capacity(children.len());
        for (child, length) in children.iter().zip(lengths) {
            let width = size(&sizes, *child, beside, side);
            if !(length.is_finite() && width.is_finite()) {
                return None;
            }
            // A box cut to its aspect ratio takes the room it is cut to.
            let (width, aspect) = (width.min(side), self.parts[*child].says.aspect().filter(|_| length > 0.0 && width > 0.0));
            let (length, width) = if across {
                cut(length, width, aspect)
            } else {
                let (w, h) = cut(width, length, aspect);
                (h, w)
            };
            boxes.push((*child, length, width));
        }
        if matches!(direction, "fromR" | "fromB") {
            boxes.reverse();
        }
        let (align, align_beside) = if across { ("horzAlign", "nodeVertAlign") } else { ("vertAlign", "nodeHorzAlign") };
        let mut at = (room - boxes.iter().map(|(_, length, _)| length).sum::<f64>()) * share(says.param(align));
        let below = Given { sizes: &sizes, fixed_shape: given.fixed_shape, depth: given.depth + 1 };
        for (child, length, width) in boxes {
            let (start, drawn) = if self.algorithm(child) == "conn" { self.connector(child, at, length, &sizes)? } else { (at, length) };
            at += length;
            let aside = (side - width) * share(says.param(align_beside));
            let place = if across { [rect[0] + start, rect[1] + aside, drawn, width] } else { [rect[0] + aside, rect[1] + start, width, drawn] };
            self.place(child, place, &below, out)?;
        }
        Some(())
    }

    /// Where a connector between two boxes of a line starts, and how long it is: the distance between
    /// them less its padding, in the middle of it.
    fn connector(&self, part: usize, at: f64, distance: f64, sizes: &Sizes<'a>) -> Option<(f64, f64)> {
        let says = &self.parts[part].says;
        let unset = |name: &str, value: &str| says.param(name).is_none_or(|v| v == value);
        if !(unset("begPts", "auto") && unset("endPts", "auto") && unset("dim", "2D")) || says.param("srcNode").or(says.param("dstNode")).is_some() {
            return None;
        }
        let mut sizes = sizes.clone();
        sizes.insert((part, "connDist"), distance);
        self.apply(part, &self.parts[part].own, &Sizes::new(), &mut sizes)?;
        let pad = |kind: &'static str| sizes.get(&(part, kind)).copied().unwrap_or(0.0);
        let padding = pad("begPad") + pad("endPad");
        Some((at + padding / 2.0, distance - padding))
    }

    /// `cycle`, `hierRoot` and `hierChild`: the drawing's arrangement as large as the part's box and
    /// the sizes its constraints give allow, aligned in the box.
    fn scale(&self, part: usize, rect: [f64; 4], given: &Given<'_, 'a>, out: &mut [Option<Placed>]) -> Option<()> {
        let sizes = self.one_length(part, [rect[2], rect[3]], given)?;
        let [x, y, w, h] = self.covered(self.under(part))?;
        let mut scale = (rect[2] / w).min(rect[3] / h);
        for p in self.under(part).filter(|p| self.algorithm(*p) != "conn") {
            let Some(natural) = sizes.get(&(p, "w")) else { continue };
            self.spend(self.under(p).len() + 1)?;
            let drawn = match self.parts[p].shape {
                Some(shape) => Some(self.stored[shape].seen()),
                None => self.covered(self.under(p)),
            };
            if let Some([_, _, width, _]) = drawn.filter(|b| b[2] > 0.0) {
                scale = scale.min(natural / width);
            }
        }
        if !(scale.is_finite() && scale > 0.0) {
            return None;
        }
        let says = &self.parts[part].says;
        let dx = rect[0] + (rect[2] - w * scale) * share(says.param("horzAlign")) - x * scale;
        let dy = rect[1] + (rect[3] - h * scale) * share(says.param("vertAlign")) - y * scale;
        for shape in self.under(part).filter_map(|p| self.parts[p].shape) {
            let [x, y, w, h] = self.stored[shape].rect;
            out[shape] = Some(Placed { rect: [x * scale + dx, y * scale + dy, w * scale, h * scale], taper: None });
        }
        Some(())
    }

    /// The sizes under a part `w` × `h` large when one length gives them all: the same ones in a box
    /// twice as wide or twice as high, or the box itself keeps its shape in every frame.
    fn one_length(&self, part: usize, [w, h]: [f64; 2], given: &Given<'_, 'a>) -> Option<Sizes<'a>> {
        let none = Sizes::new();
        let sizes = self.sizes(part, [w, h], given.sizes, &none)?;
        let size = |p: usize, kind: &'static str| sizes.get(&(p, kind)).copied();
        if self.under(part).any(|p| [size(p, "w"), size(p, "h")].iter().flatten().any(|v| !v.is_finite())) {
            return None;
        }
        if given.fixed_shape {
            return Some(sizes);
        }
        // A box placed by these algorithms that has no size of its own takes the frame's two.
        let tree = |p: usize| matches!(self.algorithm(p), "cycle" | "hierChild" | "hierRoot");
        let sized = |p: usize| match self.algorithm(p) {
            "conn" | "hierChild" | "hierRoot" => true,
            "sp" if self.parts[p].shape.is_none() => true,
            _ => size(p, "w").is_some() && size(p, "h").is_some(),
        };
        if self.under(part).any(|p| self.parts[p].parent.is_some_and(tree) && !sized(p)) {
            return None;
        }
        let kept = |(p, kind): &(usize, &str)| *p != part || matches!(*kind, "sp" | "sibSp" | "secSibSp" | "diam");
        let unchanged = [[w, 2.0 * h], [2.0 * w, h]].into_iter().any(|other| {
            let Some(other) = self.sizes(part, other, given.sizes, &none) else { return false };
            sizes.iter().filter(|(key, _)| kept(key)).all(|(key, size)| other.get(key).is_some_and(|o| same(*o, *size)))
        });
        unchanged.then_some(sizes)
    }

    /// The box the shapes of parts cover in the drawing.
    fn covered(&self, parts: Range<usize>) -> Option<[f64; 4]> {
        bounds(parts.filter_map(|p| self.parts[p].shape).map(|shape| self.stored[shape].seen()))
    }

    /// `pyra`: levels of one height on each other, whose sides go on in a straight line from the base
    /// (`linDir`: where it is) to the point. A level is a child or the child's node `pyraLvlNode`
    /// names; one with text beside it (`pyraAcctBkgdNode`) is not laid out.
    fn pyramid(&self, part: usize, rect: [f64; 4], out: &mut [Option<Placed>]) -> Option<()> {
        let says = &self.parts[part].says;
        let base_on_top = match says.param("linDir").unwrap_or("fromB") {
            "fromB" => false,
            "fromT" => true,
            _ => return None,
        };
        if says.param("txDir").is_some_and(|v| v != "fromT") {
            return None;
        }
        let children = &self.parts[part].children;
        let count = children.len();
        let (inset, height) = (rect[2] / 2.0 / count as f64, rect[3] / count as f64);
        for (i, child) in children.iter().enumerate() {
            let steps = if base_on_top { count - i } else { i + 1 };
            let half = inset * steps as f64;
            let level = [rect[0] + rect[2] / 2.0 - half, rect[1] + height * i as f64, 2.0 * half, height];
            let named = self.parts[*child].children.iter().copied().filter(|p| Some(self.parts[*p].name) == says.param("pyraLvlNode"));
            for shape in named.chain([*child]).filter_map(|p| self.parts[p].shape) {
                if self.stored[shape].rot % 180.0 != 0.0 {
                    return None;
                }
                // A trapezoid's adjust value is its inset in 1/100,000 of its shorter side.
                let taper = 100_000.0 * inset / level[2].min(level[3]);
                out[shape] = Some(Placed { rect: level, taper: Some(taper) });
            }
        }
        Some(())
    }
}

/// What a part takes from those above it.
struct Given<'g, 'a> {
    sizes: &'g Sizes<'a>,
    /// Its box has one shape in every frame: a composite above it is cut to an aspect ratio.
    fixed_shape: bool,
    depth: usize,
}

/// The same size, or neither known.
fn same(a: f64, b: f64) -> bool {
    a == b || a.is_nan() && b.is_nan()
}

#[cfg(test)]
mod tests;
