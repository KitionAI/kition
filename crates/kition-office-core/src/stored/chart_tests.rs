// Copied from kition-sdk crates/kition-office-core/src/stored/chart_tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The stored chart (T11, `office.Chart`): each value below is written as the JSON written out by
//! hand next to it (`KitDrawing` section 6 where it names a member, `KitModel` M28 and M29
//! elsewhere), and that JSON reads back as the same value; every described chart reads as the
//! stored type and is written back unchanged; the two convert.

use std::fmt::Debug;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use kition_kdm::color::{Color, ColorMod, Rgb, SchemeSlot};

use super::*;
use crate::chart::{AxisSpec, ChartKind, ChartSpec, Grouping, LabelsSpec, LegendPos, SeriesSpec};
use crate::model;

/// No `null` anywhere but as a missing point inside an array of numbers (`KitDrawing` DR15).
#[track_caller]
fn null_only_as_a_gap(v: &Value) {
    match v {
        Value::Object(map) => {
            for (key, member) in map {
                assert!(!member.is_null(), "M28(d): `{key}` is null");
                null_only_as_a_gap(member);
            }
        }
        Value::Array(items) => {
            if items.iter().any(Value::is_null) {
                assert!(items.iter().all(|i| i.is_null() || i.is_number()), "null outside an array of numbers: {v}");
            }
            items.iter().filter(|i| !i.is_null()).for_each(null_only_as_a_gap);
        }
        Value::Null => panic!("a null value"),
        _ => {}
    }
}

/// `value` is written as exactly `json`, and `json` reads back as `value`.
#[track_caller]
fn same<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: &T, json: &str) {
    let written = serde_json::to_string(value).unwrap();
    assert_eq!(written, json);
    // KitModel M31: the example conforms to its type's definition (definition_tests.rs).
    super::definition_tests::conforms::<T>(json);
    null_only_as_a_gap(&serde_json::from_str(&written).unwrap());
    let read: T = serde_json::from_str(json).unwrap();
    assert_eq!(&read, value);
}

/// What `drawing.describe` writes of `described` reads as the stored chart and is written back
/// unchanged (as JSON values: key order aside).
#[track_caller]
fn described_reads_as_stored(described: &ChartSpec) {
    let json = serde_json::to_string(described).unwrap();
    let stored: Chart = serde_json::from_str(&json).unwrap();
    let back = serde_json::to_string(&stored).unwrap();
    super::definition_tests::conforms::<Chart>(&back);
    null_only_as_a_gap(&serde_json::from_str(&back).unwrap());
    let read = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    assert_eq!(read(&back), read(&json), "{back} is not {json}");
}

fn black() -> Color {
    Color::rgb(Rgb(0, 0, 0))
}

fn white() -> Color {
    Color::rgb(Rgb(0xFF, 0xFF, 0xFF))
}

fn grid() -> Line {
    Line::solid(Color::rgb(Rgb(0xD9, 0xD9, 0xD9)), 0.75)
}

fn size(pt: f64) -> ChartText {
    ChartText { props: RunProps { font_size: Some(pt), ..Default::default() }, ..Default::default() }
}

/// A chart with inline data: the first example of `KitDrawing` section 10.9.
pub(super) fn inline_chart() -> Chart {
    Chart {
        kind: ChartKind::Column,
        title: Some("Sales".into()),
        categories: vec!["Q1".into(), "Q2".into(), "Q3".into()],
        series: vec![Series {
            fill: Some(Fill::Solid(Color::theme(SchemeSlot::Accent1))),
            stroke: Line { width: Some(1.5), ..Default::default() },
            labels: Some(DataLabels { value: true, position: Some(LabelPos::OutsideEnd), ..Default::default() }),
            points: vec![DataPoint { index: 2, fill: Some(Fill::Solid(Color::rgb(Rgb(0xC0, 0, 0)))), ..Default::default() }],
            ..Series::inline("East", vec![Some(10.0), None, Some(30.0)])
        }],
        legend: Some(LegendPos::Bottom),
        axes: vec![
            Axis { id: 1, title: Some("Quarter".into()), ..Default::default() },
            Axis {
                id: 2,
                kind: AxisKind::Value,
                position: AxisPos::Left,
                min: Some(0.0),
                max: Some(40.0),
                major_gridlines: Some(Line::default()),
                title: Some("USD".into()),
                ..Default::default()
            },
        ],
        style: Some(2),
        gap_width: Some(2.19),
        overlap: Some(-0.27),
        ..Default::default()
    }
}

pub(super) const INLINE_CHART: &str = r##"{"kind":"column","title":"Sales","categories":["Q1","Q2","Q3"],"series":[{"name":"East","values":[10.0,null,30.0],"color":{"theme":"accent1"},"lineWidth":1.5,"labels":{"value":true,"position":"outsideEnd"},"points":[{"index":2,"fill":{"color":{"rgb":"#C00000"}}}]}],"legend":"bottom","axes":[{"id":1,"kind":"category","position":"bottom","title":"Quarter"},{"id":2,"kind":"value","position":"left","min":0.0,"max":40.0,"majorGridlines":{},"title":"USD"}],"style":2,"gapWidth":2.19,"overlap":-0.27}"##;

/// A chart whose data are a workbook's cells: the second example of `KitDrawing` section 10.9.
pub(super) fn ref_chart() -> Chart {
    let column = |c: char| Series {
        name: SeriesName::Ref(CellRef::new(&format!("Sheet1!${c}$1"))),
        values: NumberData::Ref(CellRef::new(&format!("Sheet1!${c}$2:${c}$5"))),
        categories: Some(CellRef::new("Sheet1!$A$2:$A$5")),
        ..Default::default()
    };
    Chart {
        kind: ChartKind::Line,
        title: Some("Revenue".into()),
        series: vec![
            Series {
                marker: Some("circle".into()),
                smooth: true,
                trendline: Some(Trendline { kind: "linear".into(), forward: Some(1.0), ..Default::default() }),
                ..column('B')
            },
            Series { kind: Some(ChartKind::Column), secondary: true, ..column('C') },
        ],
        legend: Some(LegendPos::Right),
        axes: vec![
            Axis { id: 1, ..Default::default() },
            Axis { id: 2, kind: AxisKind::Value, position: AxisPos::Left, major_gridlines: Some(Line::default()), ..Default::default() },
        ],
        source: Some(CellRef::new("Sheet1!$A$1:$C$5")),
        ..Default::default()
    }
}

pub(super) const REF_CHART: &str = r#"{"kind":"line","title":"Revenue","categories":[],"series":[{"name":{"ref":"Sheet1!$B$1"},"values":{"ref":"Sheet1!$B$2:$B$5"},"categories":{"ref":"Sheet1!$A$2:$A$5"},"marker":"circle","smooth":true,"trendline":{"kind":"linear","forward":1.0}},{"name":{"ref":"Sheet1!$C$1"},"values":{"ref":"Sheet1!$C$2:$C$5"},"categories":{"ref":"Sheet1!$A$2:$A$5"},"kind":"column","secondary":true}],"legend":"right","axes":[{"id":1,"kind":"category","position":"bottom"},{"id":2,"kind":"value","position":"left","majorGridlines":{}}],"source":{"ref":"Sheet1!$A$1:$C$5"}}"#;

#[test]
fn t11_charts() {
    same(&Chart::default(), r#"{"kind":"column","categories":[],"series":[]}"#);
    same(&inline_chart(), INLINE_CHART);
    same(&ref_chart(), REF_CHART);
    same(&Series::default(), r#"{"name":"","values":[]}"#);
    same(
        &Chart { kind: ChartKind::Other("bubbleChart".into()), ..Default::default() },
        r#"{"kind":{"other":"bubbleChart"},"categories":[],"series":[]}"#,
    );
    same(
        &Series {
            x_values: Some(NumberData::Values(vec![Some(1.0), Some(2.5)])),
            sizes: Some(NumberData::Ref(CellRef::new("Sheet1!$D$2:$D$3"))),
            fill: Some(Fill::None),
            ..Series::inline("Bubbles", vec![Some(3.0), Some(4.0)])
        },
        r#"{"name":"Bubbles","values":[3.0,4.0],"xValues":[1.0,2.5],"sizes":{"ref":"Sheet1!$D$2:$D$3"},"fill":{"none":true}}"#,
    );
}

#[test]
fn t11_pie_labels_titles_areas_and_kept_parts() {
    let chart = Chart {
        kind: ChartKind::Pie,
        title: Some("Share".into()),
        categories: vec!["A".into(), "B".into()],
        series: vec![Series {
            values: NumberData::Values(vec![Some(3.0), Some(1.0)]),
            index: Some(0),
            labels: Some(DataLabels {
                value: false,
                position: Some(LabelPos::BestFit),
                format: LabelFormat { percent: true, number_format: Some("0%".into()), ..Default::default() },
            }),
            points: vec![DataPoint {
                index: 1,
                fill: Some(Fill::Solid(Color::theme(SchemeSlot::Accent2))),
                explosion: Some(0.1),
                ..Default::default()
            }],
            explosion: 0.05,
            ..Default::default()
        }],
        legend: Some(LegendPos::Right),
        labels: DataLabels {
            value: true,
            position: Some(LabelPos::Center),
            format: LabelFormat {
                category: true,
                separator: Some("; ".into()),
                text: ChartText { props: RunProps { font_size: Some(9.0), bold: Some(true), ..Default::default() }, ..Default::default() },
                deleted: vec![0],
                points: vec![PointLabels {
                    index: 1,
                    labels: DataLabels { value: true, position: Some(LabelPos::OutsideEnd), ..Default::default() },
                }],
                ..Default::default()
            },
        },
        title_format: ElementFormat {
            text: size(14.0),
            layout: Some(ManualLayout { x: Some(0.1), y: Some(0.02), x_edge: true, y_edge: true, ..Default::default() }),
            overlay: true,
            ..Default::default()
        },
        legend_format: ElementFormat { fill: Some(Fill::None), stroke: Line::none(), ..Default::default() },
        legend_deleted: vec![1],
        style: Some(26),
        palette: Some("colorful2".into()),
        vary_colors: true,
        first_slice_angle: 90.0,
        three_d: true,
        view3d: Some(View3d { rotation_x: 30.0, rotation_y: 0.0, depth: Some(1.0) }),
        text: ChartText { props: RunProps { font_family: Some("Inter".into()), ..Default::default() }, ..Default::default() },
        chart_area: Area {
            fill: Some(Fill::Solid(white())),
            stroke: Line::none(),
            effects: Effects {
                shadow: Some(Shadow { blur: 4.0, distance: 2.0, angle: 90.0, ..Shadow::new(black().with_alpha(0.4)) }),
                ..Default::default()
            },
            layout: None,
        },
        plot_area: Area {
            layout: Some(ManualLayout { inner: true, x: Some(0.1), y: Some(0.1), width: Some(0.8), height: Some(0.8), ..Default::default() }),
            ..Default::default()
        },
        rounded_corners: true,
        kept: ChartKept {
            xml: Some("<c:chartSpace/>".into()),
            rels: vec![KeptRel {
                id: "rId1".into(),
                rel_type: "http://schemas.microsoft.com/office/2011/relationships/chartStyle".into(),
                media: "9".into(),
                rels: Vec::new(),
            }],
        },
        ..Default::default()
    };
    same(
        &chart,
        r##"{"kind":"pie","title":"Share","categories":["A","B"],"series":[{"name":"","values":[3.0,1.0],"index":0,"labels":{"position":"bestFit","percent":true,"numberFormat":"0%"},"points":[{"index":1,"fill":{"color":{"theme":"accent2"}},"explosion":0.1}],"explosion":0.05}],"legend":"right","labels":{"value":true,"position":"center","category":true,"separator":"; ","text":{"fontSize":9.0,"bold":true},"deleted":[0],"points":[{"index":1,"value":true,"position":"outsideEnd"}]},"titleFormat":{"text":{"fontSize":14.0},"layout":{"x":0.1,"y":0.02,"xEdge":true,"yEdge":true},"overlay":true},"legendFormat":{"fill":{"none":true},"stroke":{"none":true}},"legendDeleted":[1],"style":26,"palette":"colorful2","varyColors":true,"firstSliceAngle":90.0,"threeD":true,"view3D":{"rotationX":30.0,"rotationY":0.0,"depth":1.0},"text":{"fontFamily":"Inter"},"chartArea":{"fill":{"color":{"rgb":"#FFFFFF"}},"stroke":{"none":true},"effects":{"shadow":{"color":{"rgb":"#000000","alpha":0.4},"blur":4.0,"distance":2.0,"angle":90.0}}},"plotArea":{"layout":{"inner":true,"x":0.1,"y":0.1,"width":0.8,"height":0.8}},"roundedCorners":true,"kept":{"xml":"<c:chartSpace/>","rels":[{"id":"rId1","relationshipType":"http://schemas.microsoft.com/office/2011/relationships/chartStyle","media":"9"}]}}"##,
    );
}

#[test]
fn t11_axes_series_formats_and_the_rest() {
    let series = Series {
        fill: Some(Fill::Gradient(Gradient::linear(
            vec![GradientStop { pos: 0.0, color: white() }, GradientStop { pos: 1.0, color: Color::theme(SchemeSlot::Accent1) }],
            90.0,
        ))),
        stroke: Line { width: Some(0.75), dash: Some(Dash::Preset(DashPreset::Dash)), ..Default::default() },
        marker: Some("square".into()),
        marker_size: Some(7.0),
        marker_fill: Some(Fill::Solid(Color::theme(SchemeSlot::Accent1))),
        marker_stroke: Some(Line::none()),
        marker_effects: Some(Effects::default()),
        trendline: Some(Trendline {
            kind: "polynomial".into(),
            order: Some(3),
            forward: Some(0.5),
            backward: Some(0.5),
            intercept: Some(0.0),
            name: Some("Fit".into()),
            stroke: Line::solid(Color::rgb(Rgb(0xFF, 0, 0)), 1.0),
            period: None,
        }),
        more_trendlines: vec![Trendline { kind: "movingAverage".into(), period: Some(2), ..Default::default() }],
        error_bars: Some(ErrorBars {
            kind: "custom".into(),
            value: None,
            bar_type: BarType::Plus,
            no_end_cap: true,
            stroke: Line::solid(black(), 0.75),
            plus: Some(NumberData::Values(vec![Some(1.0), Some(0.5)])),
            minus: Some(NumberData::Ref(CellRef::new("Sheet1!$D$2:$D$3"))),
        }),
        axes: vec![1, 2],
        invert_if_negative: true,
        number_format: Some("0.0".into()),
        totals: vec![1],
        ..Series::inline("Profit", vec![Some(5.0), Some(-2.0)])
    };
    let category = Axis {
        id: 1,
        kind: AxisKind::Category,
        position: AxisPos::Bottom,
        major_tick: Some(TickMark::Out),
        minor_tick: Some(TickMark::None),
        label_position: Some(TickLabelPos::NextTo),
        stroke: Some(grid()),
        text: size(9.0),
        cross_axis: 2,
        crosses: Some(Crosses::AutoZero),
        label_skip: Some(1),
        label_offset: Some(1.0),
        ..Default::default()
    };
    let value = Axis {
        id: 2,
        kind: AxisKind::Value,
        position: AxisPos::Left,
        reversed: true,
        min: Some(0.0),
        max: Some(100.0),
        major: Some(20.0),
        minor: Some(5.0),
        log_base: Some(10.0),
        number_format: Some("0".into()),
        major_gridlines: Some(grid()),
        title: Some("USD".into()),
        title_format: ElementFormat { text: ChartText { rotation: Some(-90.0), ..Default::default() }, ..Default::default() },
        cross_axis: 1,
        crosses_at: Some(0.0),
        cross_between: Some(CrossBetween::Between),
        ..Default::default()
    };
    let chart = Chart {
        kind: ChartKind::Column,
        categories: vec!["Jan".into(), "Feb".into()],
        series: vec![series],
        axes: vec![category, value],
        gap_width: Some(1.5),
        overlap: Some(1.0),
        blanks_as: Some("gap".into()),
        category_format: Some("mmm yy".into()),
        drop_lines: Some(grid()),
        up_down_bars: Some(UpDownBars {
            gap_width: Some(1.5),
            up: Some(Fill::Solid(white())),
            down: Some(Fill::Solid(black())),
            down_stroke: Line::none(),
            ..Default::default()
        }),
        data_table: Some(DataTable { horizontal: true, vertical: true, outline: true, keys: true, text: size(8.0), ..Default::default() }),
        ..Default::default()
    };
    same(
        &chart,
        r##"{"kind":"column","categories":["Jan","Feb"],"series":[{"name":"Profit","values":[5.0,-2.0],"fill":{"gradient":{"stops":[{"position":0.0,"color":{"rgb":"#FFFFFF"}},{"position":1.0,"color":{"theme":"accent1"}}],"angle":90.0}},"lineWidth":0.75,"stroke":{"dash":"dash"},"marker":"square","markerSize":7.0,"markerFill":{"color":{"theme":"accent1"}},"markerStroke":{"none":true},"markerEffects":{},"trendline":{"kind":"polynomial","order":3,"forward":0.5,"backward":0.5,"intercept":0.0,"name":"Fit","stroke":{"color":{"rgb":"#FF0000"},"width":1.0}},"moreTrendlines":[{"kind":"movingAverage","period":2}],"errorBars":{"kind":"custom","direction":"plus","noEndCap":true,"stroke":{"color":{"rgb":"#000000"},"width":0.75},"plus":[1.0,0.5],"minus":{"ref":"Sheet1!$D$2:$D$3"}},"axes":[1,2],"invertIfNegative":true,"numberFormat":"0.0","totals":[1]}],"axes":[{"id":1,"kind":"category","position":"bottom","majorTick":"out","minorTick":"none","labelPosition":"nextTo","stroke":{"color":{"rgb":"#D9D9D9"},"width":0.75},"text":{"fontSize":9.0},"crossAxis":2,"crosses":"autoZero","labelSkip":1,"labelOffset":1.0},{"id":2,"kind":"value","position":"left","reversed":true,"min":0.0,"max":100.0,"major":20.0,"minor":5.0,"logBase":10.0,"numberFormat":"0","majorGridlines":{"color":{"rgb":"#D9D9D9"},"width":0.75},"title":"USD","titleFormat":{"text":{"rotation":-90.0}},"crossAxis":1,"crossesAt":0.0,"crossBetween":"between"}],"gapWidth":1.5,"overlap":1.0,"blanksAs":"gap","categoryFormat":"mmm yy","dropLines":{"color":{"rgb":"#D9D9D9"},"width":0.75},"upDownBars":{"gapWidth":1.5,"up":{"color":{"rgb":"#FFFFFF"}},"down":{"color":{"rgb":"#000000"}},"downStroke":{"none":true}},"dataTable":{"horizontal":true,"vertical":true,"border":true,"keys":true,"text":{"fontSize":8.0}}}"##,
    );
    same(&Axis::default(), r#"{"id":0,"kind":"category","position":"bottom"}"#);
    for p in LabelPos::ALL {
        assert_eq!(LabelPos::parse(p.name()), Some(p));
        assert_eq!(serde_json::to_string(&p).unwrap(), format!("\"{}\"", p.name()));
    }
    assert_eq!(crate::chart::LABEL_POSITIONS.to_vec(), LabelPos::ALL.map(LabelPos::name).to_vec(), "the positions KitDrawing DR16a names");
}

#[test]
fn t11_malformed_charts_are_refused() {
    for bad in [
        r#"{"series":[{"lineWidth":1.0,"stroke":{"width":2.0}}]}"#,
        r#"{"series":[{"stroke":{"width":2.0}}]}"#,
        r##"{"series":[{"fill":{"color":{"rgb":"#000000"}}}]}"##,
        r##"{"series":[{"color":{"rgb":"#000000"},"fill":{"none":true}}]}"##,
        r#"{"series":[{"values":{"ref":"A1:A3","cached":[1]}}]}"#,
        r#"{"series":[{"values":["a"]}]}"#,
        r#"{"series":[{"name":3}]}"#,
        r#"{"labels":{"position":"middle"}}"#,
        r#"{"labels":{"position":"outEnd"}}"#,
        r#"{"legend":"b"}"#,
        r#"{"kind":"columnClustered"}"#,
        r#"{"axes":[{"id":1,"position":"b"}]}"#,
        r#"{"axes":[{"id":1,"majorTick":"outside"}]}"#,
        r#"{"series":[{"errorBars":{"kind":"fixedValue","direction":"both ways"}}]}"#,
    ] {
        assert!(serde_json::from_str::<Chart>(bad).is_err(), "{bad}");
    }
    // One way per thing (2026-12-09): the second layer of members, stacked types, DrawingML's codes
    // and abbreviated member names are refused.
    for bad in [
        r#"{"dataLabels":true}"#,
        r#"{"dataLabelPosition":"center"}"#,
        r#"{"gridlines":true}"#,
        r#"{"xTitle":"X"}"#,
        r#"{"yAxis":{"min":0}}"#,
        r#"{"percentStacked":true}"#,
        r#"{"kind":"stackedColumn"}"#,
        r#"{"kind":"percentBar"}"#,
        r#"{"series":[{"trendline":{"kind":"poly"}}]}"#,
        r#"{"series":[{"errorBars":{"kind":"fixedVal"}}]}"#,
        r#"{"series":[{"errorBars":{"kind":"cust","barType":"plus"}}]}"#,
        r#"{"series":[{"marker":"heart"}]}"#,
        r#"{"splitType":"pos"}"#,
        r#"{"scatterStyle":"lineMarkers"}"#,
        r#"{"blanksAs":"blank"}"#,
        r#"{"hiLowLines":{}}"#,
        r#"{"splitPos":2}"#,
        r#"{"view3d":{"rotationX":10}}"#,
        r#"{"axes":[{"id":1,"crossBetween":"midCat"}]}"#,
        r#"{"dataTable":{"outline":true}}"#,
        r#"{"text":{"textDirection":"stackedRtl"}}"#,
    ] {
        assert!(serde_json::from_str::<Chart>(bad).is_err(), "{bad}");
    }
}

#[test]
fn t11_members_left_out_read_as_their_defaults() {
    assert_eq!(serde_json::from_str::<Chart>("{}").unwrap(), Chart::default());
    assert_eq!(serde_json::from_str::<Series>("{}").unwrap(), Series::default());
    assert_eq!(serde_json::from_str::<Axis>("{}").unwrap(), Axis::default());
    assert_eq!(serde_json::from_str::<DataLabels>("{}").unwrap(), DataLabels::default());
    assert_eq!(
        serde_json::from_str::<ErrorBars>(r#"{"kind":"standardError"}"#).unwrap(),
        ErrorBars { kind: "standardError".into(), ..Default::default() }
    );
    let s: Series = serde_json::from_str(r#"{"lineWidth":2}"#).unwrap();
    assert_eq!(s.stroke, Line { width: Some(2.0), ..Default::default() });
}

#[test]
fn t11_described_charts_read_as_stored_charts_unchanged() {
    for kind in [
        ChartKind::Column,
        ChartKind::Bar,
        ChartKind::Line,
        ChartKind::LineMarkers,
        ChartKind::Area,
        ChartKind::Pie,
        ChartKind::Doughnut,
        ChartKind::Scatter,
        ChartKind::Radar,
        ChartKind::Other("stockChart".into()),
    ] {
        described_reads_as_stored(&ChartSpec::sample(kind.clone()));
        if kind.stacks() {
            for grouping in [Grouping::Stacked, Grouping::PercentStacked] {
                described_reads_as_stored(&ChartSpec { grouping, ..ChartSpec::sample(kind.clone()) });
            }
        }
    }
    described_reads_as_stored(&ChartSpec::default());
    described_reads_as_stored(&full_spec());
    // The example of `KitDrawing` section 6, as `drawing.describe` writes it.
    let example: ChartSpec = serde_json::from_value(serde_json::json!({
        "kind": "column",
        "title": "Sales",
        "categories": ["Q1", "Q2", "Q3"],
        "series": [{ "name": "East", "values": [10, null, 30], "color": { "theme": "accent1" } }],
        "legend": "bottom",
        "axes": [
            { "id": 1, "kind": "category", "position": "bottom", "title": "Quarter" },
            { "id": 2, "kind": "value", "position": "left", "majorGridlines": {}, "title": "USD" }
        ]
    }))
    .unwrap();
    described_reads_as_stored(&example);
}

/// A described chart with every member set.
fn full_spec() -> ChartSpec {
    ChartSpec {
        kind: ChartKind::Line,
        title: Some("Trend".into()),
        categories: vec!["A".into(), "B".into(), "C".into()],
        series: vec![
            SeriesSpec {
                name: "One".into(),
                values: vec![Some(1.0), None, Some(3.5)],
                color: Some(model::Color { mods: vec![ColorMod::LumMod(75_000)], ..model::Color::theme(SchemeSlot::Accent1) }),
                kind: None,
                grouping: None,
                line_width: Some(2.25),
                marker: Some("diamond".into()),
                smooth: true,
                trendline: Some(crate::chart::Trendline {
                    kind: "polynomial".into(),
                    order: Some(2),
                    period: None,
                    forward: Some(1.0),
                    backward: None,
                }),
                error_bars: Some(crate::chart::ErrorBars { kind: "percentage".into(), value: Some(0.05) }),
                secondary: false,
                points: vec![crate::chart::PointSpec::new(2, model::Color::rgb(kition_kdm::color::Rgb(0xD9, 0x48, 0x0F)))],
            },
            SeriesSpec {
                name: "Two".into(),
                values: vec![Some(2.0), Some(2.0), Some(2.0)],
                kind: Some(ChartKind::Column),
                grouping: Some(Grouping::Stacked),
                secondary: true,
                ..Default::default()
            },
        ],
        legend: Some(LegendPos::TopRight),
        grouping: Grouping::Clustered,
        labels: LabelsSpec { value: true, position: Some("top".into()), number_format: Some("#,##0".into()) },
        x_axis: AxisSpec { hidden: true, title: Some("X".into()), ..Default::default() },
        y_axis: AxisSpec {
            min: Some(-1.0),
            max: Some(5.0),
            major: Some(1.0),
            number_format: Some("0.0".into()),
            title: Some("Y".into()),
            ..Default::default()
        },
        secondary_axis: AxisSpec { max: Some(10.0), number_format: Some("0%".into()), ..Default::default() },
        text: crate::chart::ChartTextSpec {
            font_size: Some(12.0),
            color: Some(model::Color::theme(SchemeSlot::Text1)),
            font_family: Some("Inter".into()),
            bold: Some(true),
        },
    }
}

/// Cells for a test: each reference answers its numbers or its texts.
struct Sheet;

impl Cells for Sheet {
    fn numbers(&mut self, formula: &str) -> Vec<Option<f64>> {
        match formula {
            "Sheet1!$B$2:$B$5" => vec![Some(1.0), Some(2.0), None, Some(4.0)],
            "Sheet1!$C$2:$C$5" => vec![Some(5.0), Some(6.0), Some(7.0), Some(8.0)],
            _ => Vec::new(),
        }
    }
    fn texts(&mut self, formula: &str) -> Vec<String> {
        match formula {
            "Sheet1!$B$1" => vec!["North".into()],
            "Sheet1!$C$1" => vec!["South".into()],
            "Sheet1!$A$2:$A$5" => ["Q1", "Q2", "Q3", "Q4"].map(String::from).to_vec(),
            _ => Vec::new(),
        }
    }
}

#[test]
fn t11_model_charts_convert_both_ways() {
    // A description stored and described again is itself.
    let spec = full_spec();
    let stored = Chart::try_from(&spec).unwrap();
    assert_eq!(stored.series[0].fill, Some(Fill::Solid(Color::theme(SchemeSlot::Accent1).with(ColorMod::LumMod(75_000)))));
    assert_eq!(stored.series[0].stroke.width, Some(2.25));
    assert_eq!(stored.labels.position, Some(LabelPos::Top));
    assert_eq!((stored.category_axis().and_then(|a| a.title.as_deref()), stored.value_axis().and_then(|a| a.max)), (Some("X"), Some(5.0)));
    assert_eq!(ChartSpec::try_from(&stored).unwrap(), spec);
    assert_eq!(ChartSpec::try_from(&Chart::sample(ChartKind::Pie)).unwrap(), ChartSpec::sample(ChartKind::Pie));
    assert!(
        Chart::try_from(&ChartSpec { labels: LabelsSpec { position: Some("middle".into()), ..Default::default() }, ..Default::default() }).is_err()
    );
    // The stored chart described: what the description has no word for is left out.
    let described = ChartSpec::try_from(&inline_chart()).unwrap();
    assert_eq!(described.series[0].color, Some(model::Color::theme(SchemeSlot::Accent1)));
    assert_eq!(described.series[0].line_width, Some(1.5));
    assert_eq!(described.series[0].values, vec![Some(10.0), None, Some(30.0)]);
    let mut formatted = inline_chart();
    formatted.series[0].fill = Some(Fill::Gradient(Gradient::linear(Vec::new(), 0.0)));
    formatted.series[0].error_bars = Some(ErrorBars { kind: "custom".into(), ..Default::default() });
    formatted.series[0].more_trendlines = vec![Trendline { kind: "linear".into(), ..Default::default() }];
    let described = ChartSpec::try_from(&formatted).unwrap();
    assert_eq!(
        (described.series[0].color.as_ref(), described.series[0].error_bars.as_ref(), described.series[0].trendline.as_ref()),
        (None, None, None)
    );
    formatted.series[0].fill = Some(Fill::Solid(Color::auto()));
    formatted.series[0].error_bars = Some(ErrorBars { kind: "fixedValue".into(), bar_type: BarType::Minus, ..Default::default() });
    let described = ChartSpec::try_from(&formatted).unwrap();
    assert_eq!((described.series[0].color.as_ref(), described.series[0].error_bars.as_ref()), (None, None));
    // A scatter chart without categories is described with its X values (DR15).
    let scatter = Chart {
        kind: ChartKind::Scatter,
        series: vec![Series { x_values: Some(NumberData::Values(vec![Some(1.0), Some(2.5), None])), ..Series::inline("S", vec![Some(3.0); 3]) }],
        ..Default::default()
    };
    assert_eq!(ChartSpec::try_from(&scatter).unwrap().categories, vec!["1", "2.5", ""]);
    // References are described with the values they hold.
    let refs = ref_chart();
    assert!(refs.has_refs());
    assert!(ChartSpec::try_from(&refs).is_err());
    let resolved = refs.resolved(&mut Sheet);
    assert!(!resolved.has_refs());
    let described = ChartSpec::try_from(&resolved).unwrap();
    assert_eq!(described.categories, vec!["Q1", "Q2", "Q3", "Q4"]);
    assert_eq!(described.series[0].name, "North");
    assert_eq!(described.series[0].values, vec![Some(1.0), Some(2.0), None, Some(4.0)]);
    assert_eq!(
        (described.series[1].name.as_str(), described.series[1].kind.clone(), described.series[1].secondary),
        ("South", Some(ChartKind::Column), true)
    );
    assert_eq!(described.series[0].trendline.as_ref().map(|t| t.kind.as_str()), Some("linear"));
}

#[test]
fn t11_stacking_is_a_grouping() {
    // A 100% stacked area chart with a 100% stacked line series: the type is the basic one, the
    // stacking its `grouping`, and a series of its own type has a grouping of its own.
    let chart = Chart {
        kind: ChartKind::Area,
        grouping: Grouping::PercentStacked,
        categories: vec!["A".into(), "B".into()],
        series: vec![
            Series::inline("One", vec![Some(1.0), Some(3.0)]),
            Series { kind: Some(ChartKind::Line), grouping: Some(Grouping::PercentStacked), ..Series::inline("Two", vec![Some(2.0), Some(1.0)]) },
            Series { kind: Some(ChartKind::Column), ..Series::inline("Three", vec![Some(1.0), Some(1.0)]) },
        ],
        ..Default::default()
    };
    same(
        &chart,
        r#"{"kind":"area","grouping":"percentStacked","categories":["A","B"],"series":[{"name":"One","values":[1.0,3.0]},{"name":"Two","values":[2.0,1.0],"kind":"line","grouping":"percentStacked"},{"name":"Three","values":[1.0,1.0],"kind":"column"}]}"#,
    );
    assert_eq!(
        chart.series.iter().map(|s| chart.grouping_of(s)).collect::<Vec<_>>(),
        [Grouping::PercentStacked, Grouping::PercentStacked, Grouping::Clustered]
    );
    // The description has the same members: described and stored again, it is unchanged.
    let described = ChartSpec::try_from(&chart).unwrap();
    assert_eq!((described.grouping, described.series[1].grouping), (Grouping::PercentStacked, Some(Grouping::PercentStacked)));
    let again = Chart::try_from(&described).unwrap();
    assert_eq!(
        (again.grouping, again.series[1].grouping, again.series[2].grouping),
        (Grouping::PercentStacked, Some(Grouping::PercentStacked), None)
    );
    // A series' grouping goes with its own type.
    assert!(
        serde_json::from_str::<ChartSpec>(r#"{"kind":"column","categories":[],"series":[{"name":"x","values":[],"grouping":"stacked"}]}"#).is_err()
    );
}

#[test]
fn t11_further_error_bar_sets() {
    let series = Series {
        x_values: Some(NumberData::Values(vec![Some(1.0), Some(2.0)])),
        error_bars: Some(ErrorBars { kind: "fixedValue".into(), value: Some(1.0), ..Default::default() }),
        x_error_bars: Some(ErrorBars { kind: "standardError".into(), ..Default::default() }),
        more_error_bars: vec![ErrorBars {
            kind: "custom".into(),
            bar_type: BarType::Plus,
            plus: Some(NumberData::Ref(CellRef::new("Sheet1!$C$2:$C$5"))),
            ..Default::default()
        }],
        more_x_error_bars: vec![ErrorBars { kind: "percentage".into(), value: Some(0.05), bar_type: BarType::Minus, ..Default::default() }],
        ..Series::inline("S", vec![Some(3.0), Some(4.0)])
    };
    same(
        &series,
        r#"{"name":"S","values":[3.0,4.0],"xValues":[1.0,2.0],"errorBars":{"kind":"fixedValue","value":1.0},"xErrorBars":{"kind":"standardError"},"moreErrorBars":[{"kind":"custom","direction":"plus","plus":{"ref":"Sheet1!$C$2:$C$5"}}],"moreXErrorBars":[{"kind":"percentage","value":0.05,"direction":"minus"}]}"#,
    );
    assert_eq!(series.all_error_bars().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["fixedValue", "standardError", "custom", "percentage"]);
    // A further set's custom amounts are data: a reference there is resolved like any other.
    assert!(series.has_refs());
    let chart = Chart { kind: ChartKind::Scatter, series: vec![series], ..Default::default() };
    let resolved = chart.resolved(&mut Sheet);
    assert!(!resolved.has_refs());
    assert_eq!(resolved.series[0].more_error_bars[0].plus, Some(NumberData::Values(vec![Some(5.0), Some(6.0), Some(7.0), Some(8.0)])));
    // Only the first set along the values is described (DR16b); the others stay stored.
    let described = ChartSpec::try_from(&resolved).unwrap();
    assert_eq!(described.series[0].error_bars, Some(crate::chart::ErrorBars { kind: "fixedValue".into(), value: Some(1.0) }));
    assert_eq!(Chart::try_from(&described).unwrap().series[0].more_error_bars, Vec::new());
}
