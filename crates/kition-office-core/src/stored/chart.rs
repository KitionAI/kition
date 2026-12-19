// Copied from kition-sdk crates/kition-office-core/src/stored/chart.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! T11: a chart, in the form `KitDrawing` (section 6, DR15 to DR16c) describes one
//! ([`ChartSpec`]), with the formatting, axes, labels and kept parts a chart part holds added.
//!
//! A series' data are inline values (`values`, `xValues`, `sizes`, and the chart's
//! `categories`) or references into a workbook (`{"ref": "Sheet1!$B$2:$B$5"}` for the name, the
//! categories, the values, the X values and the sizes): a spreadsheet stores references, a slide
//! or a page stores values, and a reader of either reads the same type. [`Chart::resolved`]
//! replaces references by the values a kit's cells give, so a chart is described
//! ([`ChartSpec`]) with its values.

use serde::{Deserialize, Serialize};

use super::convert::ConvertError;
use super::effects::Effects;
use super::fill::Fill;
use super::line::Line;
use super::picture::KeptRel;
use super::text::RunProps;
use super::text::TextDirection;
use super::theme::ColorScheme;
use super::{is_false, is_zero};
use crate::chart::{self as described, AxisSpec, ChartKind, ChartSpec, Grouping, LegendPos, SeriesSpec};
use crate::model;

// ---------------------------------------------------------------------------------------------
// Data

/// A reference into a workbook: the formula text of a range or a cell (`Sheet1!$B$2:$B$5`),
/// written `{"ref": "…"}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub struct CellRef {
    #[serde(rename = "ref")]
    pub formula: String,
}

/// Read from an object with the one member `ref` only (a derived reader would also take `["…"]`).
impl<'de> Deserialize<'de> for CellRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<CellRef, D::Error> {
        let map = serde_json::Map::<String, serde_json::Value>::deserialize(d)?;
        match (map.len(), map.get("ref")) {
            (1, Some(serde_json::Value::String(formula))) => Ok(CellRef { formula: formula.clone() }),
            _ => Err(serde::de::Error::custom("a reference is {\"ref\": \"<formula>\"}")),
        }
    }
}

impl CellRef {
    pub fn new(formula: &str) -> CellRef {
        CellRef { formula: formula.into() }
    }
}

/// A series' name: a text, or a reference to the cell holding it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SeriesName {
    Text(String),
    Ref(CellRef),
}

impl Default for SeriesName {
    fn default() -> Self {
        SeriesName::Text(String::new())
    }
}

/// Numbers of a series: inline, one per point with `null` for a missing point (`KitDrawing`
/// DR15; the one place a stored value holds `null`), or a reference to the cells holding them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NumberData {
    Values(Vec<Option<f64>>),
    Ref(CellRef),
}

impl Default for NumberData {
    fn default() -> Self {
        NumberData::Values(Vec::new())
    }
}

impl NumberData {
    /// The inline values; `None` for a reference.
    pub fn values(&self) -> Option<&[Option<f64>]> {
        match self {
            NumberData::Values(v) => Some(v),
            NumberData::Ref(_) => None,
        }
    }
    fn is_ref(&self) -> bool {
        matches!(self, NumberData::Ref(_))
    }
}

/// What a kit answers for a reference: the cells' numbers (an empty or text cell is `None`) and
/// their texts, in order.
pub trait Cells {
    fn numbers(&mut self, formula: &str) -> Vec<Option<f64>>;
    fn texts(&mut self, formula: &str) -> Vec<String>;
}

// ---------------------------------------------------------------------------------------------
// Text, layout and areas

/// The text of a chart element: run properties (written as its own members), a rotation and
/// the way its lines run (`textDirection`, as a text body's; left out: horizontal).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartText {
    #[serde(flatten)]
    pub props: RunProps,
    /// Degrees; left out: automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_direction: Option<TextDirection>,
}

impl ChartText {
    pub fn is_default(&self) -> bool {
        *self == ChartText::default()
    }
}

/// A manual layout (`c:manualLayout`), fractions of the chart's size: `x`, `y` from its top left
/// corner when `xEdge`/`yEdge`, else offsets from the automatic position; `width`, `height` a
/// size.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ManualLayout {
    /// The layout is the plot area's inner rectangle (without tick labels).
    #[serde(skip_serializing_if = "is_false")]
    pub inner: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    #[serde(skip_serializing_if = "is_false")]
    pub x_edge: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub y_edge: bool,
}

/// The box of a title, a legend or an axis title: its text, fill, border, effects, place and
/// whether it overlaps the plot area.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ElementFormat {
    #[serde(skip_serializing_if = "ChartText::is_default")]
    pub text: ChartText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Fill>,
    #[serde(skip_serializing_if = "Line::is_empty")]
    pub stroke: Line,
    #[serde(skip_serializing_if = "no_effects")]
    pub effects: Effects,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<ManualLayout>,
    #[serde(skip_serializing_if = "is_false")]
    pub overlay: bool,
}

impl ElementFormat {
    pub fn is_default(&self) -> bool {
        *self == ElementFormat::default()
    }
}

fn no_effects(e: &Effects) -> bool {
    *e == Effects::default()
}

/// The chart area or the plot area: its fill, border, effects and (the plot area's) layout.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Area {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Fill>,
    #[serde(skip_serializing_if = "Line::is_empty")]
    pub stroke: Line,
    #[serde(skip_serializing_if = "no_effects")]
    pub effects: Effects,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<ManualLayout>,
}

impl Area {
    pub fn is_default(&self) -> bool {
        *self == Area::default()
    }
}

// ---------------------------------------------------------------------------------------------
// Labels

/// Where a data label sits (`KitDrawing` DR16a).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LabelPos {
    BestFit,
    Bottom,
    Center,
    InsideBase,
    InsideEnd,
    Left,
    OutsideEnd,
    Right,
    Top,
}

impl LabelPos {
    pub const ALL: [LabelPos; 9] = [
        LabelPos::BestFit,
        LabelPos::Bottom,
        LabelPos::Center,
        LabelPos::InsideBase,
        LabelPos::InsideEnd,
        LabelPos::Left,
        LabelPos::OutsideEnd,
        LabelPos::Right,
        LabelPos::Top,
    ];

    /// Its name, as `KitDrawing` and the stored chart write it.
    pub fn name(self) -> &'static str {
        match self {
            LabelPos::BestFit => "bestFit",
            LabelPos::Bottom => "bottom",
            LabelPos::Center => "center",
            LabelPos::InsideBase => "insideBase",
            LabelPos::InsideEnd => "insideEnd",
            LabelPos::Left => "left",
            LabelPos::OutsideEnd => "outsideEnd",
            LabelPos::Right => "right",
            LabelPos::Top => "top",
        }
    }

    pub fn parse(name: &str) -> Option<LabelPos> {
        LabelPos::ALL.into_iter().find(|p| p.name() == name)
    }

    /// Its DrawingML name (`ST_DLblPos`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            LabelPos::BestFit => "bestFit",
            LabelPos::Bottom => "b",
            LabelPos::Center => "ctr",
            LabelPos::InsideBase => "inBase",
            LabelPos::InsideEnd => "inEnd",
            LabelPos::Left => "l",
            LabelPos::OutsideEnd => "outEnd",
            LabelPos::Right => "r",
            LabelPos::Top => "t",
        }
    }

    /// The position a DrawingML `dLblPos` names.
    pub fn from_ooxml(name: &str) -> Option<LabelPos> {
        LabelPos::ALL.into_iter().find(|p| p.ooxml() == name)
    }
}

/// How data labels look, apart from whether they show the value and where they sit: what else
/// they show, their number format, separator, text, box, place, and the points whose labels are
/// deleted or set apart.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LabelFormat {
    /// Show the category name, the series name, the percentage (pie), the bubble size, the
    /// legend key.
    #[serde(skip_serializing_if = "is_false")]
    pub category: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub series: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub percent: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub bubble_size: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub legend_key: bool,
    /// A spreadsheet number format code (`0.0%`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub separator: Option<String>,
    #[serde(skip_serializing_if = "ChartText::is_default")]
    pub text: ChartText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Fill>,
    #[serde(skip_serializing_if = "Line::is_empty")]
    pub stroke: Line,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<ManualLayout>,
    /// Points whose label is deleted, by index.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<usize>,
    /// Points whose label has its own settings.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<PointLabels>,
}

impl LabelFormat {
    pub fn is_default(&self) -> bool {
        *self == LabelFormat::default()
    }
}

/// A series' or a point's data labels (`c:dLbls`, `c:dLbl`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataLabels {
    /// Show the value.
    #[serde(default, skip_serializing_if = "is_false")]
    pub value: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<LabelPos>,
    #[serde(flatten)]
    pub format: LabelFormat,
}

/// One point's label settings, by the point's index.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PointLabels {
    pub index: usize,
    #[serde(flatten)]
    pub labels: DataLabels,
}

// ---------------------------------------------------------------------------------------------
// Series

/// A series' trendline (`c:trendline`), with `KitDrawing` DR16b's members first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Trendline {
    /// One of `chart::TRENDLINES` (`linear`, `exponential`, `logarithmic`, `polynomial`, `power`,
    /// `movingAverage`); `chart::trendline_ooxml` gives DrawingML's code.
    #[serde(deserialize_with = "trendline_kind")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forward: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backward: Option<f64>,
    /// Where it crosses the value axis, when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intercept: Option<f64>,
    /// Its own name in the legend.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Line::is_empty")]
    pub stroke: Line,
}

/// Which way error bars reach from a point (DrawingML `ST_ErrBarType`), stored as `direction`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BarType {
    #[default]
    Both,
    Plus,
    Minus,
}

impl BarType {
    fn is_both(&self) -> bool {
        *self == BarType::Both
    }
}

/// A series' error bars (`c:errBars`), with `KitDrawing` DR16b's members first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ErrorBars {
    /// The amount's type: one of `chart::ERROR_BARS` (`fixedValue`, `percentage`,
    /// `standardDeviation`, `standardError`) or `custom` (amounts per point, `plus` and `minus`);
    /// `chart::error_bars_ooxml` gives DrawingML's code.
    #[serde(deserialize_with = "error_bars_kind")]
    pub kind: String,
    /// The amount in its type's unit: a value (`fixedValue`), a ratio of each value (`percentage`,
    /// 0.05 is 5%; DrawingML writes 5), a number of standard deviations (`standardDeviation`);
    /// left out: the type's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(rename = "direction", skip_serializing_if = "BarType::is_both")]
    pub bar_type: BarType,
    #[serde(skip_serializing_if = "is_false")]
    pub no_end_cap: bool,
    #[serde(skip_serializing_if = "Line::is_empty")]
    pub stroke: Line,
    /// A custom amount's plus and minus values per point.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plus: Option<NumberData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minus: Option<NumberData>,
}

/// One data point's own look (`c:dPt`), by its index.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DataPoint {
    pub index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Fill>,
    #[serde(skip_serializing_if = "Line::is_empty")]
    pub stroke: Line,
    #[serde(skip_serializing_if = "no_effects")]
    pub effects: Effects,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "marker")]
    pub marker: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker_size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker_fill: Option<Fill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker_stroke: Option<Line>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker_effects: Option<Effects>,
    /// A pie slice pulled out, as a fraction of the radius.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explosion: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invert_if_negative: Option<bool>,
}

/// One series, with `KitDrawing` DR15 and DR16a to DR16c's members first.
///
/// Its paint is `color` when it is one colour and `fill` otherwise; its pen's width is
/// `lineWidth` and the rest of the pen `stroke`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Series {
    #[serde(default)]
    pub name: SeriesName,
    #[serde(default)]
    pub values: NumberData,
    /// A reference to the series' categories (a chart with inline data has its `categories`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub categories: Option<CellRef>,
    /// A scatter or bubble series' X values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_values: Option<NumberData>,
    /// A bubble series' sizes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizes: Option<NumberData>,
    #[serde(flatten, with = "super::paint")]
    pub fill: Option<Fill>,
    /// Its own type in a combination chart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ChartKind>,
    /// Its own type's grouping, with `kind` only; left out: clustered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grouping: Option<Grouping>,
    #[serde(flatten, with = "pen")]
    pub stroke: Line,
    /// Its marker symbol: one of `chart::MARKERS`.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "marker")]
    pub marker: Option<String>,
    /// The marker's size, points, and its paint, pen and effects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_fill: Option<Fill>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_stroke: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_effects: Option<Effects>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub smooth: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trendline: Option<Trendline>,
    /// Trendlines after the first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_trendlines: Vec<Trendline>,
    /// Error bars along the values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_bars: Option<ErrorBars>,
    /// A scatter or bubble series' error bars along X.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_error_bars: Option<ErrorBars>,
    /// Sets of error bars along the values after the first (`errorBars`), in the order the part
    /// gives them; empty while `errorBars` is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_error_bars: Vec<ErrorBars>,
    /// Sets of error bars along X after the first (`xErrorBars`); empty while `xErrorBars` is
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_x_error_bars: Vec<ErrorBars>,
    /// Plotted against the secondary value axis.
    #[serde(default, skip_serializing_if = "is_false")]
    pub secondary: bool,
    /// The ids of the axes (in the chart's `axes`) it is plotted against.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub axes: Vec<u32>,
    /// Its place in the automatic colour sequence (`c:idx`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    #[serde(default, skip_serializing_if = "no_effects")]
    pub effects: Effects,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<DataLabels>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<DataPoint>,
    /// Pie slices pulled out, as a fraction of the radius.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub explosion: f64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert_if_negative: bool,
    /// The values' number format code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_format: Option<String>,
    /// A waterfall's points that are totals (drawn from zero), by index.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub totals: Vec<usize>,
}

/// A series' pen as written: its width `lineWidth` (`KitDrawing` DR16a), the rest `stroke`.
mod pen {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::Line;

    #[derive(Default, Serialize, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct Pen {
        #[serde(skip_serializing_if = "Option::is_none")]
        line_width: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stroke: Option<Line>,
    }

    pub fn serialize<S: Serializer>(stroke: &Line, s: S) -> Result<S::Ok, S::Error> {
        let rest = Line { width: None, ..stroke.clone() };
        Pen { line_width: stroke.width, stroke: (!rest.is_empty()).then_some(rest) }.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Line, D::Error> {
        let pen = Pen::deserialize(d)?;
        let mut line = pen.stroke.unwrap_or_default();
        if line.width.is_some() {
            return Err(D::Error::custom("a series' line width is `lineWidth`, not `stroke.width`"));
        }
        line.width = pen.line_width;
        Ok(line)
    }
}

impl Series {
    /// A series named `name` with inline `values`.
    pub fn inline(name: &str, values: Vec<Option<f64>>) -> Series {
        Series { name: SeriesName::Text(name.into()), values: NumberData::Values(values), ..Default::default() }
    }

    /// Whether any of its data is a reference.
    pub fn has_refs(&self) -> bool {
        matches!(self.name, SeriesName::Ref(_))
            || self.values.is_ref()
            || self.categories.is_some()
            || self.x_values.as_ref().is_some_and(NumberData::is_ref)
            || self.sizes.as_ref().is_some_and(NumberData::is_ref)
            || self.all_error_bars().any(|e| e.plus.as_ref().is_some_and(NumberData::is_ref) || e.minus.as_ref().is_some_and(NumberData::is_ref))
    }

    /// Every set of error bars it has: `errorBars`, `xErrorBars`, then the further sets of each.
    pub fn all_error_bars(&self) -> impl Iterator<Item = &ErrorBars> {
        self.error_bars.iter().chain(&self.x_error_bars).chain(&self.more_error_bars).chain(&self.more_x_error_bars)
    }
}

// ---------------------------------------------------------------------------------------------
// Axes and the rest of the chart

/// What an axis measures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AxisKind {
    #[default]
    Category,
    Value,
    Date,
    Series,
}

/// Which side of the plot area an axis is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AxisPos {
    #[default]
    Bottom,
    Left,
    Right,
    Top,
}

/// A tick mark (DrawingML `ST_TickMark`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TickMark {
    None,
    In,
    Out,
    Cross,
}

/// Where tick labels sit (DrawingML `ST_TickLblPos`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TickLabelPos {
    NextTo,
    Low,
    High,
    None,
}

/// Where an axis crosses the other (DrawingML `ST_Crosses`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Crosses {
    AutoZero,
    Min,
    Max,
}

/// Whether a value axis crosses between categories or on them (DrawingML `ST_CrossBetween`,
/// whose `midCat` is `midCategory`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CrossBetween {
    Between,
    #[serde(rename = "midCategory")]
    MidCat,
}

impl CrossBetween {
    /// Its DrawingML name, for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            CrossBetween::Between => "between",
            CrossBetween::MidCat => "midCat",
        }
    }

    /// The crossing a DrawingML `crossBetween` names.
    pub fn from_ooxml(name: &str) -> Option<CrossBetween> {
        [CrossBetween::Between, CrossBetween::MidCat].into_iter().find(|c| c.ooxml() == name)
    }
}

/// An axis as the chart part has it, with `KitDrawing` DR16a's members (`min`, `max`, `major`,
/// `numberFormat`, `hidden`) under the same names.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Axis {
    /// Its id, which series (`axes`) and the axis it crosses (`crossAxis`) name.
    pub id: u32,
    pub kind: AxisKind,
    pub position: AxisPos,
    #[serde(skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// Runs from its maximum to its minimum.
    #[serde(skip_serializing_if = "is_false")]
    pub reversed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// The distance between major and minor tick marks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub major: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minor: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_base: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub major_tick: Option<TickMark>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minor_tick: Option<TickMark>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_position: Option<TickLabelPos>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Line>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub major_gridlines: Option<Line>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minor_gridlines: Option<Line>,
    /// The tick labels' text.
    #[serde(skip_serializing_if = "ChartText::is_default")]
    pub text: ChartText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "ElementFormat::is_default")]
    pub title_format: ElementFormat,
    /// The id of the axis it crosses.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub cross_axis: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crosses: Option<Crosses>,
    /// Crosses the other axis at this value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crosses_at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cross_between: Option<CrossBetween>,
    /// Every n-th category is labelled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_skip: Option<u32>,
    /// The labels' distance from the axis, as a fraction of the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_offset: Option<f64>,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// A stock chart's up and down bars: the gap between them (a fraction of a bar's width), their
/// paints and pens.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct UpDownBars {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap_width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up: Option<Fill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub down: Option<Fill>,
    #[serde(skip_serializing_if = "Line::is_empty")]
    pub up_stroke: Line,
    #[serde(skip_serializing_if = "Line::is_empty")]
    pub down_stroke: Line,
}

/// A data table under the plot area (`c:dTable`): which borders it draws (`horizontal`,
/// `vertical`, and its outer `border`), whether it shows the legend keys, its pen and its text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct DataTable {
    #[serde(skip_serializing_if = "is_false")]
    pub horizontal: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub vertical: bool,
    #[serde(rename = "border", skip_serializing_if = "is_false")]
    pub outline: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub keys: bool,
    #[serde(skip_serializing_if = "Line::is_empty")]
    pub stroke: Line,
    #[serde(skip_serializing_if = "ChartText::is_default")]
    pub text: ChartText,
}

/// A 3-D chart's view (`view3D`): turned `rotationX` and `rotationY` degrees, `depth` as a
/// fraction of its width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct View3d {
    pub rotation_x: f64,
    pub rotation_y: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<f64>,
}

/// What a chart keeps only to write its file back unchanged: the chart part as read
/// (`c:chartSpace`) and the parts its relationships name (style and colour parts, an embedded
/// workbook). An editor or an agent never reads it; a kit writes the kept part back only while it
/// still reads as the chart (`chart::codec::patch` changes it in place).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChartKept {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xml: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rels: Vec<KeptRel>,
}

impl ChartKept {
    pub fn is_empty(&self) -> bool {
        self.xml.is_none() && self.rels.is_empty()
    }
}

/// A chart: its type and grouping, title, data, legend, data labels and axes, and every other
/// member a chart part holds. One layer: the data labels are `labels` (whether they show the value,
/// where they sit, and the rest of their look) and the axes are `axes`, each in full; what
/// `drawing.describe` gives ([`ChartSpec`]) is a subset of these members under the same names.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Chart {
    #[serde(default)]
    pub kind: ChartKind,
    /// How a column, bar, line or area chart's series stand; left out: clustered.
    #[serde(default, skip_serializing_if = "Grouping::is_clustered")]
    pub grouping: Grouping,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The categories of a chart with inline data.
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub series: Vec<Series>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legend: Option<LegendPos>,
    /// The chart's data labels: whether they show the value, where they sit, and their look.
    #[serde(default, skip_serializing_if = "is_default_labels")]
    pub labels: DataLabels,
    #[serde(default, skip_serializing_if = "ElementFormat::is_default")]
    pub title_format: ElementFormat,
    #[serde(default, skip_serializing_if = "ElementFormat::is_default")]
    pub legend_format: ElementFormat,
    /// Legend entries deleted, by index.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legend_deleted: Vec<usize>,
    /// Every axis (none for a pie or a doughnut); left out: none set, the type's automatic axes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub axes: Vec<Axis>,
    /// The chart style number (1 to 48, the format's own catalogue) and colour palette name
    /// (`colorful1`, `monochrome3`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<String>,
    /// Each point of a one-series chart takes its own colour.
    #[serde(default, skip_serializing_if = "is_false")]
    pub vary_colors: bool,
    /// The gap between bar clusters and the bars' overlap, fractions of a bar's width; a
    /// doughnut's hole, a fraction of its size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hole_size: Option<f64>,
    /// Where a pie's first slice starts, degrees clockwise from the top.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub first_slice_angle: f64,
    /// A bubble chart's bubble scale, a fraction of the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bubble_scale: Option<f64>,
    /// A scatter chart's style (`marker`, `lineMarker`, `line`, `smooth`, `smoothMarker`,
    /// `none`) and a radar chart's (`standard`, `marker`, `filled`).
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scatter_style")]
    pub scatter_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "radar_style")]
    pub radar_style: Option<String>,
    /// A pie of a pie (`pie`) or a bar of a pie (`bar`): the second plot's size (a fraction of
    /// the first), how points are split (`auto`, `custom`, `percent`, `position`, `value`;
    /// [`split_type_ooxml`] gives DrawingML's codes) and where (`splitPosition`).
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "of_pie")]
    pub of_pie: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_pie_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "split_type")]
    pub split_type: Option<String>,
    #[serde(rename = "splitPosition", default, skip_serializing_if = "Option::is_none")]
    pub split_pos: Option<f64>,
    /// How missing points are drawn (`gap`, `span`, `zero`).
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "blanks_as")]
    pub blanks_as: Option<String>,
    /// Drawn in 3-D, and its view.
    #[serde(default, skip_serializing_if = "is_false")]
    pub three_d: bool,
    #[serde(rename = "view3D", default, skip_serializing_if = "Option::is_none")]
    pub view3d: Option<View3d>,
    /// The number format of numeric categories (dates).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_format: Option<String>,
    /// Every text's defaults.
    #[serde(default, skip_serializing_if = "ChartText::is_default")]
    pub text: ChartText,
    #[serde(default, skip_serializing_if = "Area::is_default")]
    pub chart_area: Area,
    #[serde(default, skip_serializing_if = "Area::is_default")]
    pub plot_area: Area,
    #[serde(default, skip_serializing_if = "is_false")]
    pub rounded_corners: bool,
    /// The colours a theme override gives the chart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_scheme: Option<ColorScheme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_lines: Option<Line>,
    #[serde(rename = "highLowLines", default, skip_serializing_if = "Option::is_none")]
    pub hi_low_lines: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series_lines: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_down_bars: Option<UpDownBars>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_table: Option<DataTable>,
    /// The range a chart made from cells was made from, and whether its series are its rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<CellRef>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub by_rows: bool,
    #[serde(default, skip_serializing_if = "ChartKept::is_empty")]
    pub kept: ChartKept,
}

fn is_default_labels(labels: &DataLabels) -> bool {
    *labels == DataLabels::default()
}

/// The words a chart's word members take.
pub const SCATTER_STYLES: [&str; 6] = ["marker", "lineMarker", "line", "smooth", "smoothMarker", "none"];
pub const RADAR_STYLES: [&str; 3] = ["standard", "marker", "filled"];
pub const OF_PIE: [&str; 2] = ["pie", "bar"];
pub const BLANKS_AS: [&str; 3] = ["gap", "span", "zero"];
/// How a pie of a pie splits its points, each with its DrawingML `ST_SplitType` code.
pub const SPLIT_TYPES: [(&str, &str); 5] = [("auto", "auto"), ("custom", "cust"), ("percent", "percent"), ("position", "pos"), ("value", "val")];

/// The DrawingML code of a split type in words (`pos` for `position`).
pub fn split_type_ooxml(word: &str) -> Option<&'static str> {
    SPLIT_TYPES.iter().find(|(w, _)| *w == word).map(|(_, code)| *code)
}

/// The split type a DrawingML code names (`position` for `pos`).
pub fn split_type_from_ooxml(code: &str) -> Option<&'static str> {
    SPLIT_TYPES.iter().find(|(_, c)| *c == code).map(|(word, _)| *word)
}

/// Reads an optional word of `words`, saying which it may be.
fn one_of<'de, D: serde::Deserializer<'de>>(d: D, what: &str, words: &[&str]) -> Result<Option<String>, D::Error> {
    let word = Option::<String>::deserialize(d)?;
    match word {
        Some(w) if !words.contains(&w.as_str()) => Err(serde::de::Error::custom(format!("{what} is one of {}, not `{w}`", words.join(", ")))),
        other => Ok(other),
    }
}

fn scatter_style<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    one_of(d, "a scatter style", &SCATTER_STYLES)
}

fn radar_style<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    one_of(d, "a radar style", &RADAR_STYLES)
}

fn of_pie<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    one_of(d, "`ofPie`", &OF_PIE)
}

fn blanks_as<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    one_of(d, "`blanksAs`", &BLANKS_AS)
}

fn split_type<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    one_of(d, "a split type", &SPLIT_TYPES.map(|(word, _)| word))
}

fn marker<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    one_of(d, "a marker", &described::MARKERS)
}

fn trendline_kind<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    one_of(d, "a trendline's `kind`", &described::TRENDLINES).map(Option::unwrap_or_default)
}

fn error_bars_kind<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    one_of(d, "error bars' `kind`", &described::ERROR_BAR_WORDS.map(|(word, _)| word)).map(Option::unwrap_or_default)
}

impl Chart {
    /// A new chart's sample data (`ChartSpec::sample`).
    pub fn sample(kind: ChartKind) -> Chart {
        Chart::try_from(&ChartSpec::sample(kind)).unwrap_or_default()
    }

    /// Whether any series' data is a reference.
    pub fn has_refs(&self) -> bool {
        self.series.iter().any(Series::has_refs)
    }

    /// The grouping of `series`' plot: its own, with its own `kind`, else the chart's.
    pub fn grouping_of(&self, series: &Series) -> Grouping {
        match &series.kind {
            Some(_) => series.grouping.unwrap_or_default(),
            None => self.grouping,
        }
    }

    /// The places of the two main axes in `axes`: the X axis (the first category or date axis,
    /// or a scatter chart's first horizontal value axis) and the value axis (the first value axis
    /// that is not the X axis).
    pub fn main_axes(&self) -> (Option<usize>, Option<usize>) {
        let x = self
            .axes
            .iter()
            .position(|a| matches!(a.kind, AxisKind::Category | AxisKind::Date))
            .or_else(|| self.axes.iter().position(|a| a.kind == AxisKind::Value && matches!(a.position, AxisPos::Bottom | AxisPos::Top)));
        let y = self.axes.iter().enumerate().position(|(i, a)| Some(i) != x && a.kind == AxisKind::Value);
        (x, y)
    }

    /// The category (or a scatter chart's X) axis.
    pub fn category_axis(&self) -> Option<&Axis> {
        self.main_axes().0.and_then(|i| self.axes.get(i))
    }

    /// The value axis.
    pub fn value_axis(&self) -> Option<&Axis> {
        self.main_axes().1.and_then(|i| self.axes.get(i))
    }

    /// The category (or X) axis, made as the type's automatic one when there is none.
    pub fn category_axis_mut(&mut self) -> &mut Axis {
        let i = match self.main_axes().0 {
            Some(i) => i,
            None => self.push_main_axis(true),
        };
        &mut self.axes[i]
    }

    /// The value axis, made as the type's automatic one when there is none.
    pub fn value_axis_mut(&mut self) -> &mut Axis {
        let i = match self.main_axes().1 {
            Some(i) => i,
            None => self.push_main_axis(false),
        };
        &mut self.axes[i]
    }

    /// Adds the type's X (`x`) or value axis, crossing the other main axis, and gives its place.
    fn push_main_axis(&mut self, x: bool) -> usize {
        let ((x_kind, x_side), (y_kind, y_side)) = main_axis_places(&self.kind);
        let id = self.axes.iter().map(|a| a.id).max().unwrap_or(0) + 1;
        let other = if x { self.main_axes().1 } else { self.main_axes().0 }.map(|i| self.axes[i].id).unwrap_or(0);
        let (kind, position) = if x { (x_kind, x_side) } else { (y_kind, y_side) };
        self.axes.push(Axis { id, kind, position, cross_axis: other, ..Default::default() });
        let at = self.axes.len() - 1;
        if let Some(o) = self.axes.iter_mut().find(|a| a.id == other && other != 0) {
            o.cross_axis = id;
        }
        at
    }

    /// The chart with every reference replaced by what `cells` answers: names, values, X values,
    /// sizes and custom error amounts inline, and the chart's categories the first series'
    /// categories when it has none of its own.
    pub fn resolved(&self, cells: &mut dyn Cells) -> Chart {
        let mut out = self.clone();
        let mut numbers = |d: &mut NumberData| {
            if let NumberData::Ref(r) = d {
                *d = NumberData::Values(cells.numbers(&r.formula));
            }
        };
        let mut categories: Option<String> = None;
        let mut texts: Vec<(usize, String)> = Vec::new();
        for (i, s) in out.series.iter_mut().enumerate() {
            numbers(&mut s.values);
            for d in [s.x_values.as_mut(), s.sizes.as_mut()].into_iter().flatten() {
                numbers(d);
            }
            let more = s.more_error_bars.iter_mut().chain(s.more_x_error_bars.iter_mut());
            for e in s.error_bars.iter_mut().chain(s.x_error_bars.iter_mut()).chain(more) {
                for d in [e.plus.as_mut(), e.minus.as_mut()].into_iter().flatten() {
                    numbers(d);
                }
            }
            if let SeriesName::Ref(r) = &s.name {
                texts.push((i, r.formula.clone()));
            }
            if let Some(r) = s.categories.take()
                && categories.is_none()
            {
                categories = Some(r.formula);
            }
        }
        for (i, formula) in texts {
            let name = cells.texts(&formula).join(" ");
            if let Some(s) = out.series.get_mut(i) {
                s.name = SeriesName::Text(name);
            }
        }
        if let Some(formula) = categories.filter(|_| out.categories.is_empty()) {
            out.categories = cells.texts(&formula);
        }
        out
    }
}

/// The two main axes' kinds and sides for a chart of `kind`: (X, Y).
fn main_axis_places(kind: &ChartKind) -> ((AxisKind, AxisPos), (AxisKind, AxisPos)) {
    match kind {
        ChartKind::Bar => ((AxisKind::Category, AxisPos::Left), (AxisKind::Value, AxisPos::Bottom)),
        ChartKind::Scatter => ((AxisKind::Value, AxisPos::Bottom), (AxisKind::Value, AxisPos::Left)),
        _ => ((AxisKind::Category, AxisPos::Bottom), (AxisKind::Value, AxisPos::Left)),
    }
}

// ---------------------------------------------------------------------------------------------
// The description

fn stored_color(c: &model::Color) -> Result<Fill, ConvertError> {
    Ok(Fill::Solid(super::convert::stored_colour(c)?))
}

/// A stored paint as a described series colour: one colour, not the automatic one.
fn described_color(fill: &Option<Fill>) -> Result<Option<model::Color>, ConvertError> {
    match fill {
        Some(Fill::Solid(c)) if !c.is_auto() => Ok(Some(super::convert::described_colour(c)?)),
        _ => Ok(None),
    }
}

fn number_text(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { v.to_string() }
}

/// A described main axis as a stored axis of `kind` on `position` with `id`, crossing `cross`.
fn stored_axis(a: &AxisSpec, id: u32, kind: AxisKind, position: AxisPos, cross: u32) -> Axis {
    Axis {
        id,
        kind,
        position,
        hidden: a.hidden,
        min: a.min,
        max: a.max,
        major: a.major,
        number_format: a.number_format.clone(),
        major_gridlines: a.gridlines.then(|| a.gridline_stroke.clone().unwrap_or_default()),
        title: a.title.clone(),
        cross_axis: cross,
        ..Default::default()
    }
}

/// A stored axis, described (`id` 1 or 2, the default ids, read back as 0).
fn described_axis(a: &Axis, default_id: u32) -> AxisSpec {
    AxisSpec {
        id: if a.id == default_id { 0 } else { a.id },
        min: a.min,
        max: a.max,
        major: a.major,
        number_format: a.number_format.clone(),
        hidden: a.hidden,
        title: a.title.clone(),
        gridlines: a.major_gridlines.is_some(),
        gridline_stroke: a.major_gridlines.clone().filter(|line| *line != Line::default()),
    }
}

/// A described chart, stored: every member it names, nothing else set; a chart with axes has its
/// two main axes.
impl TryFrom<&ChartSpec> for Chart {
    type Error = ConvertError;
    fn try_from(c: &ChartSpec) -> Result<Chart, ConvertError> {
        let mut series = Vec::with_capacity(c.series.len());
        for s in &c.series {
            series.push(Series {
                name: SeriesName::Text(s.name.clone()),
                values: NumberData::Values(s.values.clone()),
                fill: s.color.as_ref().map(stored_color).transpose()?,
                kind: s.kind.clone(),
                grouping: s.grouping,
                stroke: Line { width: s.line_width, ..Default::default() },
                marker: s.marker.clone(),
                smooth: s.smooth,
                trendline: s.trendline.as_ref().map(|t| Trendline {
                    kind: t.kind.clone(),
                    order: t.order,
                    period: t.period,
                    forward: t.forward,
                    backward: t.backward,
                    ..Default::default()
                }),
                error_bars: s.error_bars.as_ref().map(|e| ErrorBars { kind: e.kind.clone(), value: e.value, ..Default::default() }),
                secondary: s.secondary,
                points: s
                    .points
                    .iter()
                    .map(|p| Ok(DataPoint { index: p.index, fill: Some(stored_color(&p.fill.color)?), ..Default::default() }))
                    .collect::<Result<Vec<_>, ConvertError>>()?,
                ..Default::default()
            });
        }
        let position = match c.labels.position.as_deref() {
            None => None,
            Some(name) => Some(LabelPos::parse(name).ok_or_else(|| ConvertError(format!("`{name}` is not a data label position")))?),
        };
        let mut axes = Vec::new();
        if described::has_axes(&c.kind) {
            let ((x_kind, x_side), (y_kind, y_side)) = main_axis_places(&c.kind);
            let x_id = if c.x_axis.id == 0 { 1 } else { c.x_axis.id };
            let y_id = if c.y_axis.id == 0 { 2 } else { c.y_axis.id };
            axes.push(stored_axis(&c.x_axis, x_id, x_kind, x_side, y_id));
            axes.push(stored_axis(&c.y_axis, y_id, y_kind, y_side, x_id));
            // The secondary series' axes: a hidden category axis and the secondary value axis on
            // the right, crossing it at its end.
            if c.has_secondary() {
                let value_id = if c.secondary_axis.id == 0 { described::SECONDARY_AXIS_ID } else { c.secondary_axis.id };
                let category_id = (3..).find(|id| ![x_id, y_id, value_id].contains(id)).unwrap_or(3);
                let hidden = AxisSpec { hidden: true, ..Default::default() };
                axes.push(stored_axis(&hidden, category_id, AxisKind::Category, AxisPos::Bottom, value_id));
                axes.push(Axis {
                    crosses: Some(Crosses::Max),
                    ..stored_axis(&c.secondary_axis, value_id, AxisKind::Value, AxisPos::Right, category_id)
                });
                for (s, described) in series.iter_mut().zip(&c.series) {
                    s.axes = if described.secondary { vec![category_id, value_id] } else { vec![x_id, y_id] };
                }
            }
        }
        Ok(Chart {
            kind: c.kind.clone(),
            grouping: c.grouping,
            title: c.title.clone(),
            categories: c.categories.clone(),
            series,
            legend: c.legend,
            labels: DataLabels {
                value: c.labels.value,
                position,
                format: LabelFormat { number_format: c.labels.number_format.clone(), ..Default::default() },
            },
            axes,
            text: ChartText {
                props: RunProps {
                    font_size: c.text.font_size,
                    font_family: c.text.font_family.clone(),
                    bold: c.text.bold,
                    fill: c.text.color.as_ref().map(stored_color).transpose()?,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        })
    }
}

/// The stored chart, described: the members `KitDrawing` names, with a series' colour when its
/// paint is one colour, its first trendline, and its error bars when they reach both ways along
/// the values by an amount the description has (not `custom`; the further sets are not described),
/// and its two main axes ([`Chart::main_axes`]). A scatter chart without categories is described
/// with its first series' X values as its categories (DR15). A chart whose data are references
/// fails: describe [`Chart::resolved`].
impl TryFrom<&Chart> for ChartSpec {
    type Error = ConvertError;
    fn try_from(c: &Chart) -> Result<ChartSpec, ConvertError> {
        if c.has_refs() {
            return Err(ConvertError("a chart whose data are references is described with the values they hold (`Chart::resolved`)".into()));
        }
        let mut series = Vec::with_capacity(c.series.len());
        for s in &c.series {
            let (SeriesName::Text(name), NumberData::Values(values)) = (&s.name, &s.values) else {
                return Err(ConvertError("a series' data are references".into()));
            };
            series.push(SeriesSpec {
                name: name.clone(),
                values: values.clone(),
                color: described_color(&s.fill)?,
                kind: s.kind.clone(),
                grouping: s.grouping.filter(|_| s.kind.is_some()),
                line_width: s.stroke.width,
                marker: s.marker.clone(),
                smooth: s.smooth,
                trendline: s.trendline.as_ref().map(|t| described::Trendline {
                    kind: t.kind.clone(),
                    order: t.order,
                    period: t.period,
                    forward: t.forward,
                    backward: t.backward,
                }),
                error_bars: s
                    .error_bars
                    .as_ref()
                    .filter(|e| e.bar_type == BarType::Both && e.kind != "custom")
                    .map(|e| described::ErrorBars { kind: e.kind.clone(), value: e.value }),
                secondary: s.secondary,
                // The points with one colour of their own.
                points: s
                    .points
                    .iter()
                    .filter_map(|p| match described_color(&p.fill) {
                        Ok(Some(color)) => Some(Ok(described::PointSpec::new(p.index, color))),
                        Ok(None) => None,
                        Err(error) => Some(Err(error)),
                    })
                    .collect::<Result<Vec<_>, ConvertError>>()?,
            });
        }
        let mut categories = c.categories.clone();
        if categories.is_empty()
            && c.kind == ChartKind::Scatter
            && let Some(Some(NumberData::Values(x))) = c.series.first().map(|s| &s.x_values)
        {
            categories = x.iter().map(|v| v.map(number_text).unwrap_or_default()).collect();
        }
        let (x, y) = if described::has_axes(&c.kind) { (c.category_axis(), c.value_axis()) } else { (None, None) };
        // The secondary value axis: the one the secondary series are drawn against, else another
        // value axis than the main two.
        let secondary = c.series.iter().find(|s| s.secondary).filter(|_| described::has_axes(&c.kind)).and_then(|s| {
            let main = [x.map(|a| a.id), y.map(|a| a.id)];
            s.axes
                .iter()
                .filter_map(|id| c.axes.iter().find(|a| a.id == *id))
                .find(|a| a.kind == AxisKind::Value && !main.contains(&Some(a.id)))
                .or_else(|| c.axes.iter().find(|a| a.kind == AxisKind::Value && !main.contains(&Some(a.id)) && a.position == AxisPos::Right))
        });
        Ok(ChartSpec {
            kind: c.kind.clone(),
            grouping: c.grouping,
            title: c.title.clone(),
            categories,
            series,
            legend: c.legend,
            labels: described::LabelsSpec {
                value: c.labels.value,
                position: c.labels.position.map(|p| p.name().to_string()),
                number_format: c.labels.format.number_format.clone(),
            },
            x_axis: x.map(|a| described_axis(a, 1)).unwrap_or_default(),
            y_axis: y.map(|a| described_axis(a, 2)).unwrap_or_default(),
            secondary_axis: secondary.map(|a| described_axis(a, described::SECONDARY_AXIS_ID)).unwrap_or_default(),
            text: described::ChartTextSpec {
                font_size: c.text.props.font_size,
                color: described_color(&c.text.props.fill)?,
                font_family: c.text.props.font_family.clone(),
                bold: c.text.props.bold,
            },
        })
    }
}
