// Copied from kition-sdk crates/kition-office-core/src/chart/mod.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Charts (`KitDrawing` 1.1): the chart description agents read and commands take, its DrawingML
//! codec (`c:chartSpace`, the same in DOCX, XLSX and PPTX), and the `drawing.chart` operation.
//!
//! A kit keeps its own chart model and renderer; this is the contract between them. Slide maps
//! its model to [`ChartSpec`]; Word reads and patches the chart part with [`codec`]; Sheet maps its
//! range-bound charts (their data are the sheet's cells, edited there).

pub mod codec;
#[cfg(test)]
mod kept_data_tests;
pub mod trend;
pub mod workbook;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::Color;
use crate::ops::DrawingError;

/// Most categories or series a chart may hold through a command.
pub const MAX_POINTS: usize = 10_000;
pub const MAX_SERIES: usize = 255;

/// The chart types `KitDrawing` charts edit. Others a file holds (stock, surface, bubble, 3-D,
/// the 2016 chart types) are described as [`ChartKind::Other`] with their element name: their
/// data and titles edit, their type does not change. A stacked chart is its basic type with a
/// [`Grouping`] (`{"kind": "column", "grouping": "stacked"}`), never a type of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChartKind {
    #[default]
    Column,
    Bar,
    Line,
    LineMarkers,
    Area,
    Pie,
    Doughnut,
    Scatter,
    Radar,
    Other(String),
}

impl ChartKind {
    pub fn parse(name: &str) -> Option<ChartKind> {
        serde_json::from_value(Value::String(name.into())).ok().filter(|k| !matches!(k, ChartKind::Other(_)))
    }
    /// A pie or doughnut: one series, no axes.
    pub fn is_pie(&self) -> bool {
        matches!(self, ChartKind::Pie | ChartKind::Doughnut)
    }
    /// A column, bar, line or area chart: the types that stack ([`Grouping`]).
    pub fn stacks(&self) -> bool {
        matches!(self, ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::LineMarkers | ChartKind::Area)
    }
}

/// How a column, bar, line or area chart's series stand: side by side (`clustered`, the default,
/// left out; a line or area chart's series simply overlap), stacked on each other (`stacked`), or
/// stacked to 100% (`percentStacked`). DrawingML's `c:grouping` has the same words (and `standard`,
/// which a reader reads as `clustered`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Grouping {
    #[default]
    Clustered,
    Stacked,
    PercentStacked,
}

impl Grouping {
    pub const ALL: [Grouping; 3] = [Grouping::Clustered, Grouping::Stacked, Grouping::PercentStacked];

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            Grouping::Clustered => "clustered",
            Grouping::Stacked => "stacked",
            Grouping::PercentStacked => "percentStacked",
        }
    }

    pub fn is_clustered(&self) -> bool {
        *self == Grouping::Clustered
    }

    /// The grouping a DrawingML `c:grouping` names (`standard` and anything unknown: clustered).
    pub fn from_ooxml(name: &str) -> Grouping {
        match name {
            "stacked" => Grouping::Stacked,
            "percentStacked" => Grouping::PercentStacked,
            _ => Grouping::Clustered,
        }
    }

    /// Its DrawingML word for a chart of `kind`: a line or area chart that is not stacked is
    /// `standard`.
    pub fn ooxml(self, kind: &ChartKind) -> &'static str {
        match (self, kind) {
            (Grouping::Clustered, ChartKind::Line | ChartKind::LineMarkers | ChartKind::Area) => "standard",
            (g, _) => g.name(),
        }
    }
}

/// Where the legend is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LegendPos {
    Top,
    Bottom,
    Left,
    Right,
    TopRight,
}

impl LegendPos {
    pub fn ooxml(self) -> &'static str {
        match self {
            LegendPos::Top => "t",
            LegendPos::Bottom => "b",
            LegendPos::Left => "l",
            LegendPos::Right => "r",
            LegendPos::TopRight => "tr",
        }
    }
    pub fn from_ooxml(v: &str) -> LegendPos {
        match v {
            "t" => LegendPos::Top,
            "l" => LegendPos::Left,
            "tr" => LegendPos::TopRight,
            "b" => LegendPos::Bottom,
            _ => LegendPos::Right,
        }
    }
}

/// One series.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SeriesSpec {
    pub name: String,
    /// One value per category (`null`: a gap).
    pub values: Vec<Option<f64>>,
    /// The colour of what it draws: a series drawn as a line (a line, scatter or radar series,
    /// or a line series of a combination) its line's and its markers', the others their fill's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// Its own type in a combination chart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ChartKind>,
    /// Its own type's grouping, with `kind` only; `None`: clustered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grouping: Option<Grouping>,
    /// Its line's (or its bars' outline's) width in points; `None`: the chart's style.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_width: Option<f64>,
    /// Its marker (a line, scatter or radar chart's): one of [`MARKERS`]; `None`: the type's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker: Option<String>,
    /// A line or scatter series drawn as a smooth curve.
    #[serde(skip_serializing_if = "is_false")]
    pub smooth: bool,
    /// Its trendline (a bar, column, line, area or scatter series').
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trendline: Option<Trendline>,
    /// Its error bars, on its values (a bar, column, line, area or scatter series').
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_bars: Option<ErrorBars>,
    /// Plotted against the secondary value axis (on the right) in a combination chart.
    #[serde(skip_serializing_if = "is_false")]
    pub secondary: bool,
    /// Points with a colour of their own (`c:dPt`), by their index in `values` from 0; the
    /// others take the series' `color`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<PointSpec>,
}

/// A point of a series with its own colour: `{index, fill: {color}}`, as the stored chart's
/// `c:dPt` (`stored::DataPoint`) holds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PointSpec {
    pub index: usize,
    pub fill: PointFill,
}

/// A point's paint: one colour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PointFill {
    pub color: Color,
}

impl PointSpec {
    pub fn new(index: usize, color: Color) -> Self {
        PointSpec { index, fill: PointFill { color } }
    }
}

/// A series' `points` as a call gives them: `[{index, color}]`, each index once.
fn points_param(v: &Value) -> Result<Vec<PointSpec>, DrawingError> {
    let form = "a point is {index, fill: {color}}";
    let items = v.as_array().filter(|items| items.len() <= MAX_POINTS).ok_or_else(|| DrawingError::invalid(format!("`points` is a list: {form}")))?;
    let mut out: Vec<PointSpec> = Vec::with_capacity(items.len());
    for item in items {
        if let Some(other) = item.as_object().and_then(|item| item.keys().find(|key| *key != "index" && *key != "fill")) {
            return Err(DrawingError::invalid(format!("a point has no `{other}`: {form}")));
        }
        let index = item
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|i| usize::try_from(i).ok())
            .filter(|i| *i < MAX_POINTS)
            .ok_or_else(|| DrawingError::invalid("a point's `index` is its place in the series' `values`, from 0"))?;
        let fill = item.get("fill").and_then(Value::as_object).filter(|fill| fill.len() == 1 && fill.contains_key("color"));
        let Some(fill) = fill else { return Err(DrawingError::invalid(format!("a point's `fill` is one colour: {form}"))) };
        let color = crate::model::color_param(&fill["color"]).map_err(|e| DrawingError::invalid(format!("a point's colour: {e}")))?;
        if out.iter().any(|p| p.index == index) {
            return Err(DrawingError::invalid(format!("point {index} is given twice")));
        }
        out.push(PointSpec::new(index, color));
    }
    out.sort_by_key(|p| p.index);
    Ok(out)
}

/// Trendline types in words, each with its DrawingML `ST_TrendlineType` code.
pub const TRENDLINE_WORDS: [(&str, &str); 6] = [
    ("linear", "linear"),
    ("exponential", "exp"),
    ("logarithmic", "log"),
    ("polynomial", "poly"),
    ("power", "power"),
    ("movingAverage", "movingAvg"),
];
/// Trendline types (the words of [`TRENDLINE_WORDS`]).
pub const TRENDLINES: [&str; 6] = ["linear", "exponential", "logarithmic", "polynomial", "power", "movingAverage"];
/// Error amount types in words, each with its DrawingML `ST_ErrValType` code; `custom` (amounts
/// per point) only in a stored chart.
pub const ERROR_BAR_WORDS: [(&str, &str); 5] =
    [("fixedValue", "fixedVal"), ("percentage", "percentage"), ("standardDeviation", "stdDev"), ("standardError", "stdErr"), ("custom", "cust")];
/// Error amount types a description takes (the words of [`ERROR_BAR_WORDS`] less `custom`).
pub const ERROR_BARS: [&str; 4] = ["fixedValue", "percentage", "standardDeviation", "standardError"];

/// The DrawingML code of a trendline type in words (`exp` for `exponential`).
pub fn trendline_ooxml(word: &str) -> Option<&'static str> {
    TRENDLINE_WORDS.iter().find(|(w, _)| *w == word).map(|(_, code)| *code)
}

/// The trendline type a DrawingML code names (`exponential` for `exp`).
pub fn trendline_from_ooxml(code: &str) -> Option<&'static str> {
    TRENDLINE_WORDS.iter().find(|(_, c)| *c == code).map(|(word, _)| *word)
}

/// The DrawingML code of an error amount type in words (`stdDev` for `standardDeviation`).
pub fn error_bars_ooxml(word: &str) -> Option<&'static str> {
    ERROR_BAR_WORDS.iter().find(|(w, _)| *w == word).map(|(_, code)| *code)
}

/// The error amount type a DrawingML code names (`standardDeviation` for `stdDev`).
pub fn error_bars_from_ooxml(code: &str) -> Option<&'static str> {
    ERROR_BAR_WORDS.iter().find(|(_, c)| *c == code).map(|(word, _)| *word)
}

/// The ratio of `percentage` error bars that give none: 5%.
const DEFAULT_PERCENTAGE: f64 = 0.05;

/// The amount DrawingML writes (`c:val`) for error bars of type `kind`, in words: a `percentage`
/// as a percent (5 for 0.05), any other amount as it is, and the type's default for none.
pub fn error_amount_ooxml(kind: &str, value: Option<f64>) -> f64 {
    let value = value.filter(|v| v.is_finite());
    match kind {
        "percentage" => crate::stored::quant::fraction(value.unwrap_or(DEFAULT_PERCENTAGE) * 100.0),
        _ => value.unwrap_or(1.0),
    }
}

/// The amount a chart stores for a DrawingML `c:val` of error bars of type `kind`, in words: a
/// `percentage` as a ratio (0.05 for 5), any other amount as it is.
pub fn error_amount_from_ooxml(kind: &str, val: f64) -> f64 {
    if kind == "percentage" { crate::stored::quant::fraction(val / 100.0) } else { val }
}

/// A series' trendline (`c:trendline`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Trendline {
    /// One of [`TRENDLINES`].
    pub kind: String,
    /// A polynomial's order, 2 to 6.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    /// A moving average's period, 2 or more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period: Option<u32>,
    /// How far it runs past the data, forward and backward (categories, or X units on a
    /// scatter chart).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forward: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backward: Option<f64>,
}

/// A series' error bars (`c:errBars`), both ways on its values.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ErrorBars {
    /// One of [`ERROR_BARS`].
    pub kind: String,
    /// The amount: a value (`fixedValue`), a ratio of each value (`percentage`, 0.05 is 5%), or
    /// how many standard deviations (`standardDeviation`); `None`: the default (1, 0.05 or 1).
    /// `standardError` takes none. DrawingML writes a percentage as a percent (5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

impl Trendline {
    /// Checked: a known type and order, period and extents in range.
    pub fn check(&self) -> Result<(), DrawingError> {
        if !TRENDLINES.contains(&self.kind.as_str()) {
            return Err(DrawingError::unsupported("trendline.kind", format!("trendline `{}` ({})", self.kind, TRENDLINES.join(", "))));
        }
        if self.order.is_some_and(|o| !(2..=6).contains(&o)) {
            return Err(DrawingError::invalid("a polynomial trendline's `order` is 2 to 6"));
        }
        if self.period.is_some_and(|p| !(2..=255).contains(&p)) {
            return Err(DrawingError::invalid("a moving average's `period` is 2 to 255"));
        }
        if [self.forward, self.backward].iter().flatten().any(|v| !v.is_finite() || *v < 0.0 || *v > 1e9) {
            return Err(DrawingError::invalid("`forward` and `backward` are 0 or more"));
        }
        Ok(())
    }
}

impl ErrorBars {
    /// Checked: a known type and a positive, finite amount.
    pub fn check(&self) -> Result<(), DrawingError> {
        if !ERROR_BARS.contains(&self.kind.as_str()) {
            return Err(DrawingError::unsupported("errorBars.kind", format!("error bars `{}` ({})", self.kind, ERROR_BARS.join(", "))));
        }
        if self.value.is_some_and(|v| !v.is_finite() || !(0.0..=1e12).contains(&v)) {
            return Err(DrawingError::invalid("an error amount is 0 or more"));
        }
        Ok(())
    }
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// The markers a series takes (DrawingML `ST_MarkerStyle`, whose words are plain).
pub const MARKERS: [&str; 11] = ["none", "auto", "circle", "dash", "diamond", "dot", "plus", "square", "star", "triangle", "x"];
/// Where data labels sit (`KitDrawing` DR16a; `stored::LabelPos` names their DrawingML words).
pub const LABEL_POSITIONS: [&str; 9] = ["bestFit", "bottom", "center", "insideBase", "insideEnd", "left", "outsideEnd", "right", "top"];

/// One of a chart's two main axes, described: its id (the stored chart's axis id; 0 for the
/// default id, 1 for the X axis and 2 for the value axis, which is how it is read back), its scale, labels and title, and whether it has major gridlines. Members left `None` are
/// automatic.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AxisSpec {
    pub id: u32,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// The distance between major tick marks and gridlines.
    pub major: Option<f64>,
    /// A spreadsheet number format code (`0.0%`); `None`: as the data are formatted.
    pub number_format: Option<String>,
    /// The axis (its line and labels) is not shown.
    pub hidden: bool,
    /// The axis title's text.
    pub title: Option<String>,
    /// The axis has major gridlines.
    pub gridlines: bool,
    /// Their stroke when it is not the chart's own (`office.Stroke`); only with `gridlines`.
    pub gridline_stroke: Option<crate::stored::Line>,
}

impl AxisSpec {
    /// Whether nothing but its id is set.
    pub fn is_default(&self) -> bool {
        *self == AxisSpec { id: self.id, ..AxisSpec::default() }
    }
}

/// A chart, described: its type and grouping, title, categories, series, legend, data labels and
/// its two main axes, the members of the stored chart (`office.Chart`) of the same names.
///
/// Written `{kind, grouping?, title?, categories, series, legend?, labels?, axes?, text?}`: `labels` the
/// data labels (`{value?, position?, numberFormat?}`), `axes` the category (or a scatter chart's
/// X) axis and the value axis as the stored chart's `axes` hold them (`{id, kind, position,
/// hidden?, min?, max?, major?, numberFormat?, majorGridlines?, title?}`), written for every
/// chart that has axes, and `text` its text's size, colour, font and weight (`{fontSize?, color?,
/// fontFamily?, bold?}`). A member the description does not name is refused.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ChartSpecRepr", into = "ChartSpecRepr")]
pub struct ChartSpec {
    pub kind: ChartKind,
    /// How the chart's series stand ([`Grouping`]); only a column, bar, line or area chart stacks.
    pub grouping: Grouping,
    pub title: Option<String>,
    pub categories: Vec<String>,
    pub series: Vec<SeriesSpec>,
    pub legend: Option<LegendPos>,
    /// The data labels.
    pub labels: LabelsSpec,
    /// The category (or a scatter chart's X) axis.
    pub x_axis: AxisSpec,
    /// The value axis.
    pub y_axis: AxisSpec,
    /// The secondary value axis (on the right; id [`SECONDARY_AXIS_ID`] in a chart made by a
    /// command): the axis of the series that are `secondary`, there as soon as one series is
    /// ([`ChartSpec::has_secondary`]) and described as the third of `axes`; its members are ignored
    /// while no series is secondary.
    pub secondary_axis: AxisSpec,
    /// The chart's text (its axis labels, legend and data labels, the title larger): its size,
    /// colour, font and weight, as the stored chart's `text` holds them; a member left out: the
    /// kit's own for a new chart.
    pub text: ChartTextSpec,
}

/// A chart's text, written `text: {fontSize?, color?, fontFamily?, bold?}`: the run marks a
/// chart's text takes, in the members other text takes them in (`office.Run`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ChartTextSpec {
    /// Points, [`TEXT_SIZES`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// The Latin font family.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
}

/// The members a chart's `text` takes.
pub const CHART_TEXT_MEMBERS: [&str; 4] = ["fontSize", "color", "fontFamily", "bold"];

impl ChartTextSpec {
    pub fn is_default(&self) -> bool {
        *self == ChartTextSpec::default()
    }

    /// Checks the size's range and the font's name; the size goes on the 1/100 point grid.
    fn checked(mut self) -> Result<ChartTextSpec, String> {
        self.font_size = self.font_size.map(|size| text_size(size, "text.fontSize")).transpose()?;
        if let Some(family) = &self.font_family
            && (family.trim().is_empty() || family.chars().count() > 100)
        {
            return Err("`text.fontFamily` is a font's name, 1 to 100 characters".into());
        }
        Ok(self)
    }
}

/// The members a described chart's series takes.
pub const SERIES_MEMBERS: [&str; 12] =
    ["name", "values", "color", "kind", "grouping", "lineWidth", "marker", "smooth", "trendline", "errorBars", "secondary", "points"];

/// The sizes a chart's `text.fontSize` and a table's `textSize` take, in points.
pub const TEXT_SIZES: std::ops::RangeInclusive<f64> = 1.0..=400.0;

/// `size` as a text size named `what` (`text.fontSize`): points within [`TEXT_SIZES`], on the
/// 1/100 point grid; else what it takes.
pub fn text_size(size: f64, what: &str) -> Result<f64, String> {
    if !size.is_finite() || !TEXT_SIZES.contains(&size) {
        return Err(format!("`{what}` is a size in points, 1 to 400 (14 reads on a slide), not {size}"));
    }
    Ok((size * 100.0).round() / 100.0)
}

/// The chart's data labels, as the stored chart's `labels` holds them: whether they show the
/// value, where they sit (one of [`LABEL_POSITIONS`]; `None`: the type's) and their number format
/// (a spreadsheet format code, `#,##0`, `0.0%`; `None`: as the values are formatted).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct LabelsSpec {
    #[serde(skip_serializing_if = "is_false")]
    pub value: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_format: Option<String>,
}

impl LabelsSpec {
    pub fn is_default(&self) -> bool {
        *self == LabelsSpec::default()
    }
}

/// A described axis as written: the stored axis's members of the same names.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct AxisRepr {
    id: u32,
    kind: crate::stored::AxisKind,
    position: crate::stored::AxisPos,
    #[serde(skip_serializing_if = "is_false")]
    hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    major: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    number_format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    major_gridlines: Option<crate::stored::Line>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ChartSpecRepr {
    kind: ChartKind,
    #[serde(skip_serializing_if = "Grouping::is_clustered")]
    grouping: Grouping,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    categories: Vec<String>,
    series: Vec<SeriesSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    legend: Option<LegendPos>,
    #[serde(skip_serializing_if = "LabelsSpec::is_default")]
    labels: LabelsSpec,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    axes: Vec<AxisRepr>,
    #[serde(skip_serializing_if = "ChartTextSpec::is_default")]
    text: ChartTextSpec,
}

/// The id a chart made by a command gives its secondary value axis (its hidden secondary category
/// axis is 3): the id `drawing.describe` gives it and `axes` names it by.
pub const SECONDARY_AXIS_ID: u32 = 4;

/// The kind and side of a chart's secondary value axis: a value axis on the right.
const SECONDARY_PLACE: (crate::stored::AxisKind, crate::stored::AxisPos) = (crate::stored::AxisKind::Value, crate::stored::AxisPos::Right);

/// The two main axes' kinds and sides for a chart of `kind`: (X, Y).
fn main_axis_places(kind: &ChartKind) -> ((crate::stored::AxisKind, crate::stored::AxisPos), (crate::stored::AxisKind, crate::stored::AxisPos)) {
    use crate::stored::{AxisKind, AxisPos};
    match kind {
        ChartKind::Bar => ((AxisKind::Category, AxisPos::Left), (AxisKind::Value, AxisPos::Bottom)),
        ChartKind::Scatter => ((AxisKind::Value, AxisPos::Bottom), (AxisKind::Value, AxisPos::Left)),
        _ => ((AxisKind::Category, AxisPos::Bottom), (AxisKind::Value, AxisPos::Left)),
    }
}

/// Whether a chart of `kind` has axes: not a pie or a doughnut.
pub fn has_axes(kind: &ChartKind) -> bool {
    !kind.is_pie()
}

impl From<ChartSpec> for ChartSpecRepr {
    fn from(c: ChartSpec) -> ChartSpecRepr {
        let mut axes = Vec::new();
        if has_axes(&c.kind) {
            let ((x_kind, x_side), (y_kind, y_side)) = main_axis_places(&c.kind);
            for (axis, kind, position, default_id) in [(&c.x_axis, x_kind, x_side, 1), (&c.y_axis, y_kind, y_side, 2)] {
                axes.push(AxisRepr {
                    id: if axis.id == 0 { default_id } else { axis.id },
                    kind,
                    position,
                    hidden: axis.hidden,
                    min: axis.min,
                    max: axis.max,
                    major: axis.major,
                    number_format: axis.number_format.clone(),
                    major_gridlines: axis.gridlines.then(|| axis.gridline_stroke.clone().unwrap_or_default()),
                    title: axis.title.clone(),
                });
            }
        }
        if c.has_secondary() {
            let axis = &c.secondary_axis;
            axes.push(AxisRepr {
                id: if axis.id == 0 { SECONDARY_AXIS_ID } else { axis.id },
                kind: SECONDARY_PLACE.0,
                position: SECONDARY_PLACE.1,
                hidden: axis.hidden,
                min: axis.min,
                max: axis.max,
                major: axis.major,
                number_format: axis.number_format.clone(),
                major_gridlines: axis.gridlines.then(|| axis.gridline_stroke.clone().unwrap_or_default()),
                title: axis.title.clone(),
            });
        }
        ChartSpecRepr {
            kind: c.kind,
            grouping: c.grouping,
            title: c.title,
            categories: c.categories,
            series: c.series,
            legend: c.legend,
            labels: c.labels,
            axes,
            text: c.text,
        }
    }
}

impl TryFrom<ChartSpecRepr> for ChartSpec {
    type Error = String;
    fn try_from(r: ChartSpecRepr) -> Result<ChartSpec, String> {
        use crate::stored::AxisKind;
        if !r.grouping.is_clustered() && !r.kind.stacks() {
            return Err(format!("only a column, bar, line or area chart has a `grouping` (`{}`)", r.grouping.name()));
        }
        if r.series.iter().any(|s| s.grouping.is_some() && s.kind.is_none()) {
            return Err("a series' `grouping` goes with its own `kind`".into());
        }
        if r.axes.len() > 3 {
            return Err(
                "a described chart has its two main axes, the category (or X) axis and the value axis, and with a `secondary` series its secondary value axis"
                    .into(),
            );
        }
        if let Some(p) = r.labels.position.as_deref().filter(|p| !LABEL_POSITIONS.contains(p)) {
            return Err(format!("`labels.position` is one of {}, not `{p}`", LABEL_POSITIONS.join(", ")));
        }
        let spec = |a: &AxisRepr, default_id: u32| AxisSpec {
            id: if a.id == default_id { 0 } else { a.id },
            min: a.min,
            max: a.max,
            major: a.major,
            number_format: a.number_format.clone(),
            hidden: a.hidden,
            title: a.title.clone(),
            gridlines: a.major_gridlines.is_some(),
            gridline_stroke: a.major_gridlines.clone().filter(|line| *line != crate::stored::Line::default()),
        };
        // The X axis is the category (or date) axis, or a scatter chart's horizontal value axis.
        let x = r
            .axes
            .iter()
            .position(|a| matches!(a.kind, AxisKind::Category | AxisKind::Date))
            .or_else(|| r.axes.iter().position(|a| matches!(a.position, crate::stored::AxisPos::Bottom | crate::stored::AxisPos::Top)));
        // The value axis; with another one on the right, that is the secondary value axis.
        let value_at = |skip: &[Option<usize>], right: bool| {
            r.axes
                .iter()
                .enumerate()
                .position(|(i, a)| !skip.contains(&Some(i)) && a.kind == AxisKind::Value && (a.position == SECONDARY_PLACE.1) == right)
        };
        let y = value_at(&[x], false).or_else(|| value_at(&[x], true));
        let secondary = value_at(&[x, y], true);
        let has_secondary = has_axes(&r.kind) && r.series.iter().any(|s| s.secondary);
        if secondary.is_some() && !has_secondary {
            return Err(format!(
                "the secondary value axis (on the right, {SECONDARY_AXIS_ID}) goes with a series that is `secondary: true`: no series of this chart is"
            ));
        }
        Ok(ChartSpec {
            kind: r.kind,
            grouping: r.grouping,
            title: r.title,
            categories: r.categories,
            series: r.series,
            legend: r.legend,
            labels: r.labels,
            x_axis: x.map(|i| spec(&r.axes[i], 1)).unwrap_or_default(),
            y_axis: y.map(|i| spec(&r.axes[i], 2)).unwrap_or_default(),
            secondary_axis: secondary.map(|i| spec(&r.axes[i], SECONDARY_AXIS_ID)).unwrap_or_default(),
            text: r.text.checked()?,
        })
    }
}

impl ChartSpec {
    /// A new chart's data: three categories, two series, as an inserted chart starts.
    pub fn sample(kind: ChartKind) -> Self {
        ChartSpec {
            title: Some("Chart Title".into()),
            // A scatter chart's categories are its X values: numbers.
            categories: if kind == ChartKind::Scatter {
                vec!["1".into(), "2".into(), "3".into()]
            } else {
                vec!["Category 1".into(), "Category 2".into(), "Category 3".into()]
            },
            series: vec![
                SeriesSpec { name: "Series 1".into(), values: vec![Some(4.3), Some(2.5), Some(3.5)], ..Default::default() },
                SeriesSpec { name: "Series 2".into(), values: vec![Some(2.4), Some(4.4), Some(1.8)], ..Default::default() },
            ],
            legend: Some(LegendPos::Bottom),
            y_axis: AxisSpec { gridlines: has_axes(&kind), ..Default::default() },
            kind,
            ..Default::default()
        }
    }

    /// Whether the chart has a secondary value axis: it has axes and a series is `secondary`.
    pub fn has_secondary(&self) -> bool {
        has_axes(&self.kind) && self.series.iter().any(|s| s.secondary)
    }

    /// The grouping of the plot of `kind` (the chart's, or a series' own with its `grouping`).
    pub fn grouping_of(&self, series: &SeriesSpec) -> Grouping {
        match &series.kind {
            Some(_) => series.grouping.unwrap_or_default(),
            None => self.grouping,
        }
    }
}

/// What a change does to an axis, which it names by `id` (the id `drawing.describe` gives); `None`
/// leaves a member as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AxisChange {
    pub id: u32,
    pub min: Option<Option<f64>>,
    pub max: Option<Option<f64>>,
    pub major: Option<Option<f64>>,
    pub number_format: Option<Option<String>>,
    pub hidden: Option<bool>,
    pub title: Option<Option<String>>,
    /// `majorGridlines`: a stroke (`{}`: the chart's own) shows them, `null` hides them.
    pub gridlines: Option<bool>,
    /// The stroke `majorGridlines` gave, when not `{}`.
    pub gridline_stroke: Option<crate::stored::Line>,
    /// `kind` and `position` as `drawing.describe` writes them: read, so a description is written
    /// back as it was read, and checked against the axis `id` names.
    pub place: (Option<crate::stored::AxisKind>, Option<crate::stored::AxisPos>),
}

/// The members an axis change takes.
/// The members a described chart's axis takes.
pub const AXIS_MEMBERS: [&str; 10] = ["id", "kind", "position", "min", "max", "major", "numberFormat", "hidden", "title", "majorGridlines"];

/// A new chart's `axes` as `drawing.describe` wrote them for another chart, made this chart's: an
/// axis named by its `kind` and `position` takes the id of the axis of that place (1 the
/// category, or a scatter chart's X, axis; 2 the value axis; 4 the secondary value axis, a value
/// axis on the right), and one without `majorGridlines` has none, as it read. A described chart inserts as it was described, with no kit's help.
pub fn new_chart_axes(given: &mut Value, kind: &ChartKind) {
    let Some(axes) = given.get_mut("axes").and_then(Value::as_array_mut) else { return };
    let (x, y) = main_axis_places(kind);
    for axis in axes.iter_mut().filter_map(Value::as_object_mut) {
        let read = |key: &str| axis.get(key).cloned();
        let place = (
            read("kind").and_then(|k| serde_json::from_value::<crate::stored::AxisKind>(k).ok()),
            read("position").and_then(|p| serde_json::from_value::<crate::stored::AxisPos>(p).ok()),
        );
        let id = match place {
            (Some(k), Some(p)) if (k, p) == x => Some(1),
            (Some(k), Some(p)) if (k, p) == y => Some(2),
            (Some(k), Some(p)) if (k, p) == SECONDARY_PLACE => Some(SECONDARY_AXIS_ID),
            _ => None,
        };
        if let Some(id) = id {
            axis.insert("id".into(), Value::from(id));
        }
        axis.entry("majorGridlines").or_insert(Value::Null);
    }
}

/// The ids of `c`'s axes in words, for a change that names another: the two main axes, and the
/// secondary value axis or when it comes.
fn axis_ids(c: &ChartSpec) -> String {
    if !has_axes(&c.kind) {
        return "a pie or doughnut chart has no axes".into();
    }
    let id = |axis: &AxisSpec, default: u32| if axis.id == 0 { default } else { axis.id };
    let main = format!(
        "its axes are {} (the {} axis) and {} (the value axis)",
        id(&c.x_axis, 1),
        if c.kind == ChartKind::Scatter { "X" } else { "category" },
        id(&c.y_axis, 2)
    );
    if c.has_secondary() {
        format!("{main}, and {} (the secondary value axis, on the right), as `drawing.describe` gives them", id(&c.secondary_axis, SECONDARY_AXIS_ID))
    } else {
        format!(
            "{main}, as `drawing.describe` gives them; axis {SECONDARY_AXIS_ID}, the secondary value axis on the right, is there once a series is `secondary: true` (in the same call too)"
        )
    }
}

/// What a change does to one series' look; `None` leaves a member as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeriesFormat {
    pub color: Option<Option<Color>>,
    pub line_width: Option<Option<f64>>,
    pub marker: Option<Option<String>>,
    pub smooth: Option<bool>,
    pub trendline: Option<Option<Trendline>>,
    pub error_bars: Option<Option<ErrorBars>>,
    pub secondary: Option<bool>,
    /// Its own type in a combination chart (`null`: the chart's).
    pub kind: Option<Option<ChartKind>>,
    /// Its own type's grouping (`null`: clustered).
    pub grouping: Option<Option<Grouping>>,
    /// The points with their own colour, all of them (`[]`: none).
    pub points: Option<Vec<PointSpec>>,
}

/// A number or null at `p[k]` (`Some(None)`: null), checked by `ok`.
fn number_or_null(p: &Value, k: &str, ok: impl Fn(f64) -> bool) -> Result<Option<Option<f64>>, DrawingError> {
    match p.get(k) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && ok(*n))
            .map(|n| Some(Some(n)))
            .ok_or_else(|| DrawingError::invalid(format!("`{k}` is out of range"))),
    }
}

/// A text from `allowed` or null at `p[k]`.
fn choice_or_null(p: &Value, k: &str, allowed: &[&str]) -> Result<Option<Option<String>>, DrawingError> {
    match p.get(k) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) if allowed.contains(&s.as_str()) => Ok(Some(Some(s.clone()))),
        Some(_) => Err(DrawingError::invalid(format!("`{k}` is one of {} or null", allowed.join(", ")))),
    }
}

impl AxisChange {
    fn parse(p: &Value) -> Result<AxisChange, DrawingError> {
        if let Some(other) = p.as_object().and_then(|o| o.keys().find(|k| !AXIS_MEMBERS.contains(&k.as_str()))) {
            return Err(DrawingError::invalid(format!("an axis has no `{other}`: it is {{id, {}}}", AXIS_MEMBERS[1..].join("?, ") + "?")));
        }
        let id = p
            .get("id")
            .and_then(Value::as_u64)
            .and_then(|id| u32::try_from(id).ok())
            .ok_or_else(|| {
                DrawingError::invalid(
                    "an axis is named by its `id`, as `drawing.describe` gives it: a new chart's are 1, the category axis (a scatter chart's X), 2, the value axis, and 4, the secondary value axis once a series is `secondary: true` (or give its `kind` and `position` as described)",
                )
            })?;
        let title = match p.get("title") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::String(t)) if t.chars().count() <= 1000 => Some(Some(t.clone())),
            Some(_) => return Err(DrawingError::invalid("an axis's `title` is a text (at most 1000 characters) or null")),
        };
        // One form: a stroke as `office.Stroke` stores it (`{}` the chart's own), or null for none.
        let (gridlines, gridline_stroke) = match p.get("majorGridlines") {
            None => (None, None),
            Some(Value::Null) => (Some(false), None),
            Some(v @ Value::Object(_)) => {
                let line: crate::stored::Line = serde_json::from_value(v.clone()).map_err(|e| {
                    DrawingError::invalid(format!(
                        "`majorGridlines` is {v}: a stroke as `office.Stroke` stores it (`{{}}` the chart's own, `{{\"color\": {{\"rgb\": \"#D9D9D9\"}}, \"width\": 0.75}}`), or null for none: {e}"
                    ))
                })?;
                (Some(true), (line != crate::stored::Line::default()).then_some(line))
            }
            Some(v) => {
                return Err(DrawingError::invalid(format!(
                    "`majorGridlines` is {v}: a stroke as `office.Stroke` stores it (`{{}}` the chart's own), or null for none"
                )));
            }
        };
        let word = |key: &str, words: &str| -> Result<Option<Value>, DrawingError> {
            match p.get(key) {
                None => Ok(None),
                Some(v @ Value::String(_)) => Ok(Some(v.clone())),
                Some(v) => Err(DrawingError::invalid(format!("an axis's `{key}` is {words}, as `drawing.describe` writes it, not {v}"))),
            }
        };
        let kind = word("kind", "category, value or date")?
            .map(|k| {
                serde_json::from_value::<crate::stored::AxisKind>(k.clone())
                    .map_err(|_| DrawingError::invalid(format!("an axis's `kind` is category, value or date, not {k}")))
            })
            .transpose()?;
        let position = word("position", "bottom, left, top or right")?
            .map(|w| {
                serde_json::from_value::<crate::stored::AxisPos>(w.clone())
                    .map_err(|_| DrawingError::invalid(format!("an axis's `position` is bottom, left, top or right, not {w}")))
            })
            .transpose()?;
        let number_format = match p.get("numberFormat") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::String(s)) if !s.is_empty() && s.chars().count() <= 255 => Some(Some(s.clone())),
            Some(_) => return Err(DrawingError::invalid("`numberFormat` is a format code (at most 255 characters) or null")),
        };
        let hidden = match p.get("hidden") {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err(DrawingError::invalid("`hidden` is true or false")),
        };
        let a = AxisChange {
            id,
            title,
            gridlines,
            gridline_stroke,
            min: number_or_null(p, "min", |_| true)?,
            max: number_or_null(p, "max", |_| true)?,
            major: number_or_null(p, "major", |n| n > 0.0)?,
            number_format,
            hidden,
            place: (kind, position),
        };
        if let (Some(Some(min)), Some(Some(max))) = (a.min, a.max)
            && min >= max
        {
            return Err(DrawingError::invalid("an axis's `min` is below its `max`"));
        }
        Ok(a)
    }
    fn apply(&self, a: &mut AxisSpec) -> Result<(), DrawingError> {
        if let Some(v) = self.min {
            a.min = v;
        }
        if let Some(v) = self.max {
            a.max = v;
        }
        if let Some(v) = self.major {
            a.major = v;
        }
        if let Some(v) = &self.number_format {
            a.number_format.clone_from(v);
        }
        if let Some(v) = self.hidden {
            a.hidden = v;
        }
        if let Some(v) = &self.title {
            a.title.clone_from(v);
        }
        if let Some(v) = self.gridlines {
            a.gridlines = v;
            a.gridline_stroke = if v { self.gridline_stroke.clone() } else { None };
        }
        if let (Some(min), Some(max)) = (a.min, a.max)
            && min >= max
        {
            return Err(DrawingError::invalid("an axis's `min` is below its `max`"));
        }
        Ok(())
    }
}

impl SeriesFormat {
    fn parse(p: &Value) -> Result<SeriesFormat, DrawingError> {
        let color = match p.get("color") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(c) => Some(Some(crate::model::color_param(c).map_err(|e| DrawingError::invalid(format!("a series colour: {e}")))?)),
        };
        let smooth = match p.get("smooth") {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err(DrawingError::invalid("`smooth` is true or false")),
        };
        // The whole description, `{kind, ...}`; `null` removes it.
        let trendline = match p.get("trendline") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v @ Value::Object(_)) => {
                Some(Some(serde_json::from_value::<Trendline>(v.clone()).map_err(|e| DrawingError::invalid(format!("trendline: {e}")))?))
            }
            Some(_) => return Err(DrawingError::invalid("a `trendline` is {kind, order?, period?, forward?, backward?} or null")),
        };
        if let Some(Some(t)) = &trendline {
            t.check()?;
        }
        let error_bars = match p.get("errorBars") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v @ Value::Object(_)) => {
                Some(Some(serde_json::from_value::<ErrorBars>(v.clone()).map_err(|e| DrawingError::invalid(format!("errorBars: {e}")))?))
            }
            Some(_) => return Err(DrawingError::invalid("`errorBars` is {kind, value?} or null")),
        };
        if let Some(Some(e)) = &error_bars {
            e.check()?;
        }
        let secondary = match p.get("secondary") {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err(DrawingError::invalid("`secondary` is true or false")),
        };
        let kind = match p.get("kind") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::String(k)) => {
                Some(Some(ChartKind::parse(k).ok_or_else(|| DrawingError::unsupported("chart.series.kind", format!("chart type `{k}`")))?))
            }
            Some(_) => return Err(DrawingError::invalid("a series' `kind` is a chart type or null")),
        };
        let grouping = match p.get("grouping") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => Some(Some(
                serde_json::from_value::<Grouping>(v.clone())
                    .map_err(|_| DrawingError::invalid("a series' `grouping` is clustered, stacked, percentStacked or null"))?,
            )),
        };
        let points = p.get("points").filter(|v| !v.is_null()).map(points_param).transpose()?;
        Ok(SeriesFormat {
            grouping,
            points,
            color,
            line_width: number_or_null(p, "lineWidth", |n| (0.0..=100.0).contains(&n))?,
            marker: choice_or_null(p, "marker", &MARKERS)?,
            smooth,
            trendline,
            error_bars,
            secondary,
            kind,
        })
    }
    fn apply(&self, s: &mut SeriesSpec) {
        if let Some(v) = &self.color {
            s.color.clone_from(v);
        }
        if let Some(v) = self.line_width {
            s.line_width = v;
        }
        if let Some(v) = &self.marker {
            s.marker.clone_from(v);
        }
        if let Some(v) = self.smooth {
            s.smooth = v;
        }
        if let Some(v) = &self.trendline {
            s.trendline.clone_from(v);
        }
        if let Some(v) = &self.error_bars {
            s.error_bars.clone_from(v);
        }
        if let Some(v) = self.secondary {
            s.secondary = v;
        }
        if let Some(v) = &self.kind {
            s.kind.clone_from(v);
        }
        if let Some(v) = self.grouping {
            s.grouping = v;
        }
        if let Some(v) = &self.points {
            s.points.clone_from(v);
        }
    }
}

/// What a `drawing.chart` command changes; `None` leaves a member as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartChange {
    pub kind: Option<ChartKind>,
    pub grouping: Option<Grouping>,
    pub title: Option<Option<String>>,
    pub legend: Option<Option<LegendPos>>,
    pub categories: Option<Vec<String>>,
    pub series: Option<Vec<SeriesSpec>>,
    /// The axes changed, each by its id.
    pub axes: Option<Vec<AxisChange>>,
    /// `labels.value`.
    pub label_value: Option<bool>,
    /// `labels.position` (`null`: the type's).
    pub label_position: Option<Option<String>>,
    /// `labels.numberFormat` (`null`: as the values are formatted).
    pub label_number_format: Option<Option<String>>,
    /// Series' looks by position, their data left as they are.
    pub series_format: Option<Vec<(usize, SeriesFormat)>>,
    /// `text`: each member given set (`null`: the kit's own), the others kept; `text: null`: the
    /// kit's own for every member.
    pub text: Option<Option<TextChange>>,
}

/// A change of a chart's `text`: each member given is set, `null` the kit's own; the others kept.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextChange {
    pub font_size: Option<Option<f64>>,
    pub color: Option<Option<Color>>,
    pub font_family: Option<Option<String>>,
    pub bold: Option<Option<bool>>,
}

impl TextChange {
    fn parse(given: &Value) -> Result<TextChange, DrawingError> {
        let Some(members) = given.as_object() else {
            return Err(DrawingError::invalid("a chart's `text` is {fontSize?, color?, fontFamily?, bold?}, or null for the kit's own"));
        };
        if let Some(other) = members.keys().find(|key| !CHART_TEXT_MEMBERS.contains(&key.as_str())) {
            return Err(DrawingError::invalid(format!(
                "a chart's `text` has no `{other}`: it takes {}, for all of its axes', legend's and labels' text",
                CHART_TEXT_MEMBERS.join(", ")
            )));
        }
        let given: serde_json::Map<String, Value> =
            members.iter().filter(|(_, value)| !value.is_null()).map(|(key, value)| (key.clone(), value.clone())).collect();
        let set: ChartTextSpec =
            serde_json::from_value(Value::Object(given)).map_err(|error| DrawingError::invalid(format!("a chart's `text`: {error}")))?;
        let set = set.checked().map_err(DrawingError::invalid)?;
        let member = |key: &str| members.get(key).map(Value::is_null);
        Ok(TextChange {
            font_size: member("fontSize").map(|null| if null { None } else { set.font_size }),
            color: member("color").map(|null| if null { None } else { set.color.clone() }),
            font_family: member("fontFamily").map(|null| if null { None } else { set.font_family.clone() }),
            bold: member("bold").map(|null| if null { None } else { set.bold }),
        })
    }

    fn apply(&self, text: &mut ChartTextSpec) {
        if let Some(size) = self.font_size {
            text.font_size = size;
        }
        if let Some(color) = &self.color {
            text.color.clone_from(color);
        }
        if let Some(family) = &self.font_family {
            text.font_family.clone_from(family);
        }
        if let Some(bold) = self.bold {
            text.bold = bold;
        }
    }
}

/// The parameters of `drawing.chart` other than the object's `id`, and where each member that
/// once stood beside them is now.
/// The members a described chart takes (`seriesFormat` with `drawing.chart` only).
pub const CHART_MEMBERS: [&str; 10] = ["kind", "grouping", "title", "legend", "categories", "series", "axes", "labels", "seriesFormat", "text"];
const MOVED: [(&str, &str); 7] = [
    ("dataLabels", "`labels.value`"),
    ("dataLabelPosition", "`labels.position`"),
    ("gridlines", "an axis's `majorGridlines` in `axes`"),
    ("xTitle", "an axis's `title` in `axes`"),
    ("yTitle", "an axis's `title` in `axes`"),
    ("xAxis", "the axis in `axes`, by its `id`"),
    ("yAxis", "the axis in `axes`, by its `id`"),
];

impl ChartChange {
    /// Whether it changes the data (categories or series), not only properties.
    pub fn touches_data(&self) -> bool {
        self.categories.is_some() || self.series.is_some()
    }

    /// From `drawing.chart` parameters: `{ids, kind?, grouping?, title?: text | null, legend?: pos |
    /// null, categories?, series?: [{name, values, color?}], labels?: {value?, position?,
    /// numberFormat?}, axes?: [{id, min?, max?, major?, numberFormat?, hidden?, title?,
    /// majorGridlines?}], seriesFormat?, text?: {fontSize?, color?, fontFamily?, bold?}}`, the members of the description.
    pub fn parse(p: &Value) -> Result<ChartChange, DrawingError> {
        if let Some(key) = p.as_object().and_then(|object| object.keys().find(|k| *k != "ids" && !CHART_MEMBERS.contains(&k.as_str()))) {
            return Err(DrawingError::invalid(match MOVED.iter().find(|(old, _)| old == key) {
                Some((_, now)) => format!("a chart has no `{key}`: it is {now}"),
                None => format!("a chart has no `{key}`: it takes {}", CHART_MEMBERS.join(", ")),
            }));
        }
        let text = |k: &str| -> Result<Option<Option<String>>, DrawingError> {
            match p.get(k) {
                None => Ok(None),
                Some(Value::Null) => Ok(Some(None)),
                Some(Value::String(s)) if s.chars().count() <= 1000 => Ok(Some(Some(s.clone()))),
                Some(_) => Err(DrawingError::invalid(format!("`{k}` is a text (at most 1000 characters) or null"))),
            }
        };
        let kind = match p.get("kind") {
            None => None,
            Some(Value::String(s)) => Some(ChartKind::parse(s).ok_or_else(|| DrawingError::unsupported("chart.kind", format!("chart type `{s}`")))?),
            Some(_) => return Err(DrawingError::invalid("`kind` is a chart type")),
        };
        let legend = match p.get("legend") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => Some(Some(
                serde_json::from_value::<LegendPos>(v.clone())
                    .map_err(|_| DrawingError::invalid("legend is top, bottom, left, right, topRight or null"))?,
            )),
        };
        let categories = match p.get("categories") {
            None => None,
            Some(Value::Array(a)) if a.len() <= MAX_POINTS => Some(
                a.iter()
                    .map(|v| match v {
                        Value::String(s) => Ok(s.clone()),
                        Value::Number(n) => Ok(n.to_string()),
                        _ => Err(DrawingError::invalid("a category is a text")),
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Some(_) => return Err(DrawingError::invalid(format!("`categories` is a list of at most {MAX_POINTS} texts"))),
        };
        let series = match p.get("series") {
            None => None,
            Some(Value::Array(a)) if !a.is_empty() && a.len() <= MAX_SERIES => {
                let mut out = Vec::with_capacity(a.len());
                for (i, s) in a.iter().enumerate() {
                    let name = s.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                    // A series is given whole, its data with its look: one form, never a look alone.
                    let values = match s.get("values") {
                        None => {
                            return Err(DrawingError::invalid(format!(
                                "`series[{i}]` has no `values`: a series needs `values` (a number per category, null for a gap); to restyle a series give its name and values again, with its look"
                            )));
                        }
                        Some(Value::Array(v)) if v.len() <= MAX_POINTS => v,
                        Some(v) => {
                            let given = match v {
                                Value::Array(list) => format!("a list of {} values", list.len()),
                                other => other.to_string(),
                            };
                            return Err(DrawingError::invalid(format!(
                                "`series[{i}].values` is {given}: a list of at most {MAX_POINTS} numbers, one per category (null for a gap)"
                            )));
                        }
                    }
                    .iter()
                        .map(|v| match v {
                            Value::Null => Ok(None),
                            v => v.as_f64().filter(|n| n.is_finite()).map(Some).ok_or_else(|| DrawingError::invalid("a value is a number or null")),
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut spec = SeriesSpec { name, values, ..Default::default() };
                    SeriesFormat::parse(s)?.apply(&mut spec);
                    out.push(spec);
                }
                Some(out)
            }
            Some(_) => return Err(DrawingError::invalid(format!("`series` is a list of 1 to {MAX_SERIES} series"))),
        };
        let axes = match p.get("axes") {
            None => None,
            Some(Value::Array(a)) if !a.is_empty() && a.len() <= 8 => Some(a.iter().map(AxisChange::parse).collect::<Result<Vec<_>, _>>()?),
            Some(_) => {
                return Err(DrawingError::invalid(
                    "`axes` is a list of axes, each {id, min?, max?, major?, numberFormat?, hidden?, title?, majorGridlines?}",
                ));
            }
        };
        let grouping = match p.get("grouping") {
            None => None,
            Some(v) => Some(
                serde_json::from_value::<Grouping>(v.clone())
                    .map_err(|_| DrawingError::invalid("`grouping` is clustered, stacked or percentStacked"))?,
            ),
        };
        let labels = match p.get("labels") {
            None => None,
            Some(Value::Object(labels)) => {
                if let Some(other) = labels.keys().find(|k| !["value", "position", "numberFormat"].contains(&k.as_str())) {
                    return Err(DrawingError::invalid(format!("`labels` has no `{other}`: it is {{value?, position?, numberFormat?}}")));
                }
                Some(labels)
            }
            Some(_) => return Err(DrawingError::invalid("`labels` is {value?, position?, numberFormat?}")),
        };
        let label_value = match labels.and_then(|l| l.get("value")) {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err(DrawingError::invalid("`labels.value` is true or false")),
        };
        let label_position = match labels.map(|l| Value::Object(l.clone())) {
            None => None,
            Some(l) => choice_or_null(&l, "position", &LABEL_POSITIONS)
                .map_err(|_| DrawingError::invalid(format!("`labels.position` is one of {} or null", LABEL_POSITIONS.join(", "))))?,
        };
        let series_format = match p.get("seriesFormat") {
            None => None,
            Some(Value::Array(a)) if a.len() <= MAX_SERIES => Some(
                a.iter()
                    .map(|f| {
                        let i = f
                            .get("index")
                            .and_then(Value::as_u64)
                            .and_then(|i| usize::try_from(i).ok())
                            .ok_or_else(|| DrawingError::invalid("a series format names its series by `index`"))?;
                        Ok((i, SeriesFormat::parse(f)?))
                    })
                    .collect::<Result<Vec<_>, DrawingError>>()?,
            ),
            Some(_) => {
                return Err(DrawingError::invalid(
                    "`seriesFormat` is a list of {index, color?, points?, lineWidth?, marker?, smooth?, trendline?, errorBars?}",
                ));
            }
        };
        let change = ChartChange {
            axes,
            label_value,
            label_position,
            label_number_format: match labels.and_then(|l| l.get("numberFormat")) {
                None => None,
                Some(Value::Null) => Some(None),
                Some(Value::String(s)) if !s.is_empty() && s.chars().count() <= 255 => Some(Some(s.clone())),
                Some(_) => return Err(DrawingError::invalid("`labels.numberFormat` is a format code (`#,##0`, at most 255 characters) or null")),
            },
            series_format,
            text: match p.get("text") {
                None => None,
                Some(Value::Null) => Some(None),
                Some(given) => Some(Some(TextChange::parse(given)?)),
            },
            kind,
            grouping,
            title: text("title")?,
            legend,
            categories,
            series,
        };
        if change == ChartChange::default() {
            return Err(DrawingError::invalid("give something to change"));
        }
        Ok(change)
    }

    /// Applies the change to `c`. A type change of a chart whose type is not editable, or a pie
    /// given several series, fails.
    pub fn apply(&self, c: &mut ChartSpec) -> Result<(), DrawingError> {
        if let Some(k) = &self.kind {
            if let ChartKind::Other(name) = &c.kind {
                return Err(DrawingError::unsupported("chart.kind", format!("a {name} chart keeps its type")));
            }
            c.kind = k.clone();
            if !c.kind.stacks() && self.grouping.is_none() {
                c.grouping = Grouping::Clustered;
            }
        }
        if let Some(t) = &self.title {
            c.title.clone_from(t);
        }
        if let Some(g) = self.grouping {
            c.grouping = g;
        }
        if !c.grouping.is_clustered() && !c.kind.stacks() {
            return Err(DrawingError::unsupported("grouping", "only a column, bar, line or area chart stacks"));
        }
        if let Some(l) = self.legend {
            c.legend = l;
        }
        if let Some(b) = self.label_value {
            c.labels.value = b;
        }
        match &self.text {
            None => {}
            Some(None) => c.text = ChartTextSpec::default(),
            Some(Some(change)) => change.apply(&mut c.text),
        }
        if let Some(cats) = &self.categories {
            c.categories.clone_from(cats);
        }
        if let Some(series) = &self.series {
            // A series keeps its colour and its own type unless given new ones.
            let old = std::mem::take(&mut c.series);
            c.series = series
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let prev = old.get(i);
                    SeriesSpec {
                        color: s.color.clone().or_else(|| prev.and_then(|p| p.color.clone())),
                        kind: s.kind.clone().or_else(|| prev.and_then(|p| p.kind.clone())),
                        grouping: s.grouping.or_else(|| prev.and_then(|p| p.grouping)),
                        line_width: s.line_width.or_else(|| prev.and_then(|p| p.line_width)),
                        marker: s.marker.clone().or_else(|| prev.and_then(|p| p.marker.clone())),
                        smooth: s.smooth || prev.is_some_and(|p| p.smooth),
                        trendline: s.trendline.clone().or_else(|| prev.and_then(|p| p.trendline.clone())),
                        error_bars: s.error_bars.clone().or_else(|| prev.and_then(|p| p.error_bars.clone())),
                        secondary: s.secondary || prev.is_some_and(|p| p.secondary),
                        points: if s.points.is_empty() { prev.map(|p| p.points.clone()).unwrap_or_default() } else { s.points.clone() },
                        ..s.clone()
                    }
                })
                .collect();
        }
        if let Some(p) = &self.label_position {
            c.labels.position.clone_from(p);
        }
        if let Some(f) = &self.label_number_format {
            c.labels.number_format.clone_from(f);
        }
        for (i, f) in self.series_format.iter().flatten() {
            let kind = c.kind.clone();
            let s = c.series.get_mut(*i).ok_or_else(|| DrawingError::invalid(format!("the chart has no series {i}")))?;
            // Pies, doughnuts and radar charts take neither trendlines nor error bars.
            let own = s.kind.clone().unwrap_or_else(|| kind.clone());
            if (own.is_pie() || own == ChartKind::Radar) && (matches!(f.trendline, Some(Some(_))) || matches!(f.error_bars, Some(Some(_)))) {
                let property = if matches!(f.trendline, Some(Some(_))) { "trendline" } else { "errorBars" };
                return Err(DrawingError::unsupported(property, "pie, doughnut and radar series take neither trendlines nor error bars"));
            }
            f.apply(s);
            if s.grouping.is_some() && s.kind.is_none() {
                return Err(DrawingError::invalid("a series' `grouping` goes with its own `kind`"));
            }
            // A combination: series of a pie or doughnut, or of a radar chart, mix with no other type.
            let own = s.kind.clone().unwrap_or_else(|| kind.clone());
            if s.secondary && (own.is_pie() || own == ChartKind::Radar) {
                return Err(DrawingError::unsupported("secondary", "a pie, doughnut or radar series has no secondary axis"));
            }
            if s.kind.as_ref().is_some_and(|k| k.is_pie() || *k == ChartKind::Radar || matches!(k, ChartKind::Other(_))) {
                return Err(DrawingError::unsupported(
                    "chart.series.kind",
                    "a series of a combination is a column, bar, line, area or scatter series",
                ));
            }
        }
        // The axes, after the series: a series made `secondary` in this change brings the secondary
        // value axis, which the same change may format.
        for a in self.axes.iter().flatten() {
            let id = |axis: &AxisSpec, default: u32| if axis.id == 0 { default } else { axis.id };
            #[derive(Clone, Copy, PartialEq)]
            enum Which {
                X,
                Y,
                Secondary,
            }
            let which = if !has_axes(&c.kind) {
                None
            } else if a.id == id(&c.x_axis, 1) {
                Some(Which::X)
            } else if a.id == id(&c.y_axis, 2) {
                Some(Which::Y)
            } else if c.has_secondary() && a.id == id(&c.secondary_axis, SECONDARY_AXIS_ID) {
                Some(Which::Secondary)
            } else {
                None
            };
            let Some(which) = which else {
                return Err(DrawingError::invalid(format!("the chart has no axis {}: {}", a.id, axis_ids(c))));
            };
            let (x_place, y_place) = main_axis_places(&c.kind);
            let place = match which {
                Which::X => x_place,
                Which::Y => y_place,
                Which::Secondary => SECONDARY_PLACE,
            };
            if a.place.0.is_some_and(|kind| kind != place.0) || a.place.1.is_some_and(|position| position != place.1) {
                let word = |value: Value| value.as_str().map(str::to_owned).unwrap_or_default();
                return Err(DrawingError::invalid(format!(
                    "axis {} is the {} axis on the {}, as `drawing.describe` gives it: its `kind` and `position` say another",
                    a.id,
                    word(serde_json::to_value(place.0).unwrap_or_default()),
                    word(serde_json::to_value(place.1).unwrap_or_default())
                )));
            }
            let axis = match which {
                Which::X => &mut c.x_axis,
                Which::Y => &mut c.y_axis,
                Which::Secondary => &mut c.secondary_axis,
            };
            a.apply(axis)?;
        }
        // Without a secondary series the chart has no secondary axis, nor its formatting.
        if !c.has_secondary() {
            c.secondary_axis = AxisSpec::default();
        }
        // Every series has one value per category, and a point only where it has a value.
        let n = c.categories.len();
        for s in &mut c.series {
            s.values.resize(n, None);
            if let Some(point) = s.points.iter().find(|p| p.index >= n) {
                return Err(DrawingError::invalid(format!("series `{}` has no point {} (it has {n}, counted from 0)", s.name, point.index)));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_change_parses_and_applies() {
        let mut c = ChartSpec::sample(ChartKind::Column);
        c.series[0].color = Some(Color::theme(crate::model::SchemeSlot::Accent2));
        let ch = ChartChange::parse(
            &json!({ "kind": "line", "title": null, "legend": "top", "categories": ["A", "B"], "series": [{ "name": "X", "values": [1, null] }] }),
        )
        .unwrap();
        ch.apply(&mut c).unwrap();
        assert_eq!((c.kind.clone(), c.title.clone(), c.legend), (ChartKind::Line, None, Some(LegendPos::Top)));
        assert_eq!(c.series.len(), 1);
        assert_eq!(c.series[0].values, vec![Some(1.0), None]);
        assert_eq!(c.series[0].color, Some(Color::theme(crate::model::SchemeSlot::Accent2)), "the series keeps its colour");
        // Fewer categories than values: values follow the categories.
        ChartChange::parse(&json!({ "categories": ["A"] })).unwrap().apply(&mut c).unwrap();
        assert_eq!(c.series[0].values, vec![Some(1.0)]);
    }

    #[test]
    fn bad_changes_are_refused() {
        assert_eq!(ChartChange::parse(&json!({})).unwrap_err().code, "invalid");
        assert_eq!(ChartChange::parse(&json!({ "kind": "hologram" })).unwrap_err().code, "unsupported");
        assert!(ChartChange::parse(&json!({ "series": [] })).is_err());
        assert!(ChartChange::parse(&json!({ "series": [{ "name": "a", "values": ["x"] }] })).is_err());
        assert!(ChartChange::parse(&json!({ "legend": "middle" })).is_err());
        let mut other = ChartSpec { kind: ChartKind::Other("stockChart".into()), ..Default::default() };
        assert_eq!(ChartChange::parse(&json!({ "kind": "pie" })).unwrap().apply(&mut other).unwrap_err().code, "unsupported");
    }

    /// A series given without `values` (a colour alone, to restyle it) is refused saying the
    /// member is missing and the one form: its name and values again, with its look.
    #[test]
    fn a_series_without_values_is_refused_with_the_one_form() {
        let error =
            ChartChange::parse(&json!({ "series": [{ "name": "a", "values": [1] }, { "name": "b", "color": { "rgb": "#FF0000" } }] })).unwrap_err();
        assert_eq!(error.code, "invalid");
        for words in ["`series[1]` has no `values`", "a series needs `values` (a number per category", "give its name and values again"] {
            assert!(error.message.contains(words), "{}", error.message);
        }
        let error = ChartChange::parse(&json!({ "series": [{ "name": "a", "values": 3 }] })).unwrap_err();
        assert!(error.message.contains("`series[0].values` is 3: a list of at most"), "{}", error.message);
    }

    #[test]
    fn axis_and_series_format_changes_parse_check_and_apply() {
        let mut c = ChartSpec::sample(ChartKind::Line);
        let change = ChartChange::parse(&json!({
            "axes": [{ "id": 2, "min": 0, "max": 100, "major": 20, "numberFormat": "0%" }, { "id": 1, "hidden": true }],
            "labels": { "position": "top" },
            "seriesFormat": [{ "index": 1, "lineWidth": 3, "marker": "circle", "smooth": true, "color": { "rgb": "#FF0000" } }]
        }))
        .unwrap();
        assert!(!change.touches_data(), "formatting is not data");
        change.apply(&mut c).unwrap();
        assert_eq!((c.y_axis.min, c.y_axis.max, c.y_axis.major, c.y_axis.number_format.as_deref()), (Some(0.0), Some(100.0), Some(20.0), Some("0%")));
        assert!(c.x_axis.hidden);
        assert_eq!(c.labels.position.as_deref(), Some("top"));
        assert_eq!((c.series[1].line_width, c.series[1].marker.as_deref(), c.series[1].smooth), (Some(3.0), Some("circle"), true));
        // null returns a member to automatic; an axis's min stays below its max.
        ChartChange::parse(&json!({ "axes": [{ "id": 2, "max": null }] })).unwrap().apply(&mut c).unwrap();
        assert_eq!(c.y_axis.max, None);
        assert!(ChartChange::parse(&json!({ "axes": [{ "id": 2, "min": 5, "max": 5 }] })).is_err());
        assert!(
            ChartChange::parse(&json!({ "axes": [{ "id": 2, "min": 200 }] }))
                .unwrap()
                .apply(&mut ChartSpec { y_axis: AxisSpec { max: Some(100.0), ..Default::default() }, ..c.clone() })
                .is_err()
        );
        assert!(ChartChange::parse(&json!({ "axes": [{ "id": 2, "major": 0 }] })).is_err());
        assert!(ChartChange::parse(&json!({ "labels": { "position": "middle" } })).is_err());
        assert!(ChartChange::parse(&json!({ "labels": { "position": "t" } })).is_err(), "a file format's short name is not a position");
        assert!(ChartChange::parse(&json!({ "seriesFormat": [{ "index": 0, "marker": "heart" }] })).is_err());
        // A series' own type and axis; a pie series has no secondary axis.
        let mut combo = ChartSpec::sample(ChartKind::Column);
        ChartChange::parse(&json!({ "seriesFormat": [{ "index": 1, "kind": "line", "secondary": true }] })).unwrap().apply(&mut combo).unwrap();
        assert_eq!((combo.series[1].kind.clone(), combo.series[1].secondary), (Some(ChartKind::Line), true));
        assert!(ChartChange::parse(&json!({ "seriesFormat": [{ "index": 1, "kind": "pie" }] })).unwrap().apply(&mut combo).is_err());
        // Trendlines and error bars, in full; pies refuse them.
        let mut lines = ChartSpec::sample(ChartKind::Line);
        ChartChange::parse(
            &json!({ "seriesFormat": [{ "index": 0, "trendline": { "kind": "linear" }, "errorBars": { "kind": "fixedValue", "value": 0.5 } }] }),
        )
        .unwrap()
        .apply(&mut lines)
        .unwrap();
        assert_eq!(
            (lines.series[0].trendline.as_ref().unwrap().kind.as_str(), lines.series[0].error_bars.as_ref().unwrap().value),
            ("linear", Some(0.5))
        );
        ChartChange::parse(&json!({ "seriesFormat": [{ "index": 0, "trendline": null }] })).unwrap().apply(&mut lines).unwrap();
        assert_eq!(lines.series[0].trendline, None);
        assert!(ChartChange::parse(&json!({ "seriesFormat": [{ "index": 0, "trendline": { "kind": "spline" } }] })).is_err());
        assert!(ChartChange::parse(&json!({ "seriesFormat": [{ "index": 0, "trendline": { "kind": "polynomial", "order": 9 } }] })).is_err());
        // A percentage is a ratio in a chart and a percent in a DrawingML part.
        for (ratio, percent) in [(0.05, 5.0), (0.07, 7.0), (0.125, 12.5), (1.5, 150.0)] {
            assert_eq!(error_amount_ooxml("percentage", Some(ratio)), percent);
            assert_eq!(error_amount_from_ooxml("percentage", percent), ratio);
        }
        assert_eq!((error_amount_ooxml("fixedValue", Some(0.05)), error_amount_from_ooxml("fixedValue", 5.0)), (0.05, 5.0));
        assert_eq!((error_amount_ooxml("percentage", None), error_amount_ooxml("standardDeviation", None)), (5.0, 1.0));
        let mut pie = ChartSpec::sample(ChartKind::Pie);
        let e =
            ChartChange::parse(&json!({ "seriesFormat": [{ "index": 0, "trendline": { "kind": "linear" } }] })).unwrap().apply(&mut pie).unwrap_err();
        assert_eq!(e.property.as_deref(), Some("trendline"));
        assert!(ChartChange::parse(&json!({ "seriesFormat": [{ "index": 9, "smooth": true }] })).unwrap().apply(&mut c).is_err());
        // A series given anew keeps its look unless given another.
        ChartChange::parse(&json!({ "series": [{ "name": "A", "values": [1, 2, 3] }, { "name": "B", "values": [3, 2, 1] }] }))
            .unwrap()
            .apply(&mut c)
            .unwrap();
        assert_eq!((c.series[1].line_width, c.series[1].marker.as_deref()), (Some(3.0), Some("circle")));
    }

    /// A combination chart's secondary value axis is axis 4 (one way per thing, 2026-12-10): there
    /// as soon as a series is `secondary: true`, so the change that makes the series secondary
    /// formats it too; `drawing.describe` gives it as the third of `axes` (a value axis on the
    /// right), which reads back; a chart without a secondary series has no axis 4, and the
    /// refusal says when it comes.
    #[test]
    fn the_secondary_value_axis_is_axis_4_from_the_call_that_makes_a_series_secondary() {
        let mut c = ChartSpec::sample(ChartKind::Column);
        let refused = ChartChange::parse(&json!({ "axes": [{ "id": 4, "max": 1 }] })).unwrap().apply(&mut c.clone()).unwrap_err();
        for words in ["the chart has no axis 4", "1 (the category axis) and 2 (the value axis)", "once a series is `secondary: true`"] {
            assert!(refused.message.contains(words), "{}", refused.message);
        }
        ChartChange::parse(&json!({
            "seriesFormat": [{ "index": 1, "kind": "line", "secondary": true }],
            "axes": [{ "id": 4, "numberFormat": "0%", "min": 0, "max": 0.7 }, { "id": 2, "numberFormat": "#,##0" }]
        }))
        .unwrap()
        .apply(&mut c)
        .unwrap();
        assert!(c.has_secondary());
        assert_eq!((c.secondary_axis.number_format.as_deref(), c.secondary_axis.min, c.secondary_axis.max), (Some("0%"), Some(0.0), Some(0.7)));
        assert_eq!(c.y_axis.number_format.as_deref(), Some("#,##0"));
        let described = serde_json::to_value(&c).unwrap();
        assert_eq!(described["axes"][2], json!({ "id": 4, "kind": "value", "position": "right", "min": 0.0, "max": 0.7, "numberFormat": "0%" }));
        assert_eq!(serde_json::from_value::<ChartSpec>(described.clone()).unwrap(), c, "the description reads back");
        // Inserted from its description, a chart has the same axis 4, by its kind and position.
        let mut given = described.clone();
        given["axes"][2]["id"] = json!(77);
        new_chart_axes(&mut given, &ChartKind::Column);
        assert_eq!(given["axes"][2]["id"], json!(4));
        // Back on the primary axis, the series takes the secondary axis with it.
        ChartChange::parse(&json!({ "seriesFormat": [{ "index": 1, "secondary": false }] })).unwrap().apply(&mut c).unwrap();
        assert!(!c.has_secondary() && c.secondary_axis.is_default());
        assert_eq!(serde_json::to_value(&c).unwrap()["axes"].as_array().map(Vec::len), Some(2));
        let stray = json!({ "kind": "column", "categories": ["A"], "series": [{ "name": "a", "values": [1] }],
            "axes": [{ "id": 1, "kind": "category", "position": "bottom" }, { "id": 2, "kind": "value", "position": "left" }, { "id": 4, "kind": "value", "position": "right" }] });
        assert!(serde_json::from_value::<ChartSpec>(stray).is_err(), "a secondary axis goes with a secondary series");
    }

    /// One way per thing (2026-12-09): stacking is a grouping, the data labels are `labels` and the
    /// axes are named by id in `axes`; the old members, a stacked type of its own and a trendline or
    /// error bars by name alone are refused, saying where the member is now.
    #[test]
    fn stacking_labels_and_axes_have_one_form() {
        let mut c = ChartSpec::sample(ChartKind::Column);
        ChartChange::parse(&json!({ "grouping": "percentStacked", "labels": { "value": true }, "axes": [{ "id": 1, "title": "Quarter" }, { "id": 2, "majorGridlines": null }] }))
            .unwrap()
            .apply(&mut c)
            .unwrap();
        assert_eq!(
            (c.grouping, c.labels.value, c.x_axis.title.as_deref(), c.y_axis.gridlines),
            (Grouping::PercentStacked, true, Some("Quarter"), false)
        );
        let described = serde_json::to_value(&c).unwrap();
        assert_eq!(described["grouping"], "percentStacked");
        assert_eq!(described["labels"], json!({ "value": true }));
        assert_eq!(
            described["axes"],
            json!([{ "id": 1, "kind": "category", "position": "bottom", "title": "Quarter" }, { "id": 2, "kind": "value", "position": "left" }])
        );
        assert_eq!(serde_json::from_value::<ChartSpec>(described).unwrap(), c, "the description reads back");
        // Changed to a pie, the chart stands clustered; a pie does not stack.
        ChartChange::parse(&json!({ "kind": "pie" })).unwrap().apply(&mut c).unwrap();
        assert_eq!(c.grouping, Grouping::Clustered);
        assert!(ChartChange::parse(&json!({ "grouping": "stacked" })).unwrap().apply(&mut c).is_err());
        for (old, now) in [
            (json!({ "dataLabels": true }), "`labels.value`"),
            (json!({ "dataLabelPosition": "top" }), "`labels.position`"),
            (json!({ "gridlines": true }), "`majorGridlines`"),
            (json!({ "xTitle": "X" }), "`title` in `axes`"),
            (json!({ "yAxis": { "min": 0 } }), "by its `id`"),
        ] {
            let error = ChartChange::parse(&old).unwrap_err();
            assert!(error.message.contains(now), "{old}: {}", error.message);
        }
        for bad in [
            json!({ "kind": "stackedColumn" }),
            json!({ "seriesFormat": [{ "index": 0, "trendline": "linear" }] }),
            json!({ "seriesFormat": [{ "index": 0, "errorBars": "standardError" }] }),
            json!({ "seriesFormat": [{ "index": 0, "trendline": { "kind": "poly" } }] }),
            json!({ "axes": [{ "min": 0 }] }),
        ] {
            assert!(ChartChange::parse(&bad).is_err(), "{bad}");
        }
        for bad in [
            json!({ "kind": "stackedColumn", "categories": [], "series": [] }),
            json!({ "kind": "pie", "grouping": "stacked", "categories": [], "series": [] }),
            json!({ "kind": "column", "categories": [], "series": [], "dataLabels": true }),
        ] {
            assert!(serde_json::from_value::<ChartSpec>(bad.clone()).is_err(), "{bad}");
        }
    }
}
