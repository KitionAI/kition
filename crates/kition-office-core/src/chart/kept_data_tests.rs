// Copied from kition-sdk crates/kition-office-core/src/chart/kept_data_tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! What a chart's data hold beyond their description stays through an edit of the chart.

use super::codec::{bind_workbook, patch, read};
use super::{ChartKind, SeriesSpec};

/// A chart part with `plot` in its plot area and a workbook it takes its data from.
fn part(plot: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><c:chart><c:plotArea><c:layout/>{plot}<c:catAx><c:axId val="1"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart><c:externalData r:id="rId1"/></c:chartSpace>"#
    )
}

fn points(values: &[&str]) -> String {
    let pts: String = values.iter().enumerate().map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#)).collect();
    format!(r#"<c:ptCount val="{}"/>{pts}"#, values.len())
}

/// Data source `name` from cells `cells`: numbers with number format `code`.
fn numbers(name: &str, cells: &str, code: &str, values: &[&str]) -> String {
    format!(
        "<c:{name}><c:numRef><c:f>{cells}</c:f><c:numCache><c:formatCode>{code}</c:formatCode>{}</c:numCache></c:numRef></c:{name}>",
        points(values)
    )
}

fn texts(name: &str, cells: &str, values: &[&str]) -> String {
    format!("<c:{name}><c:strRef><c:f>{cells}</c:f><c:strCache>{}</c:strCache></c:strRef></c:{name}>", points(values))
}

fn series(i: usize, data: &str) -> String {
    format!(r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/>{}{data}</c:ser>"#, texts("tx", "Sheet1!$B$1", &["S"]))
}

fn chart(name: &str, series: &str) -> String {
    format!(r#"<c:{name}>{series}<c:axId val="1"/><c:axId val="2"/></c:{name}>"#)
}

/// `part` with a title, the smallest change of its looks.
fn titled(part: &str) -> String {
    let mut spec = read(part).unwrap();
    spec.title = Some("Revenue".into());
    let out = patch(part, &spec).unwrap();
    assert_eq!(read(&out).unwrap(), spec);
    out
}

/// Two measured runs, each with X values of its own.
fn runs() -> String {
    let run =
        |i, x: &[&str], y: &[&str]| series(i, &(numbers("xVal", "Sheet1!$A$2:$A$3", "0.0", x) + &numbers("yVal", "Sheet1!$B$2:$B$3", "0.0", y)));
    part(&chart("scatterChart", &(run(0, &["1", "2"], &["5", "6"]) + &run(1, &["10", "20"], &["7", "8"]))))
}

#[test]
fn a_title_leaves_every_series_its_own_x_values() {
    let part = runs();
    let own = numbers("xVal", "Sheet1!$A$2:$A$3", "0.0", &["10", "20"]);
    assert!(titled(&part).contains(&own));
    // A value changed: the X values stay, no longer from the workbook.
    let mut spec = read(&part).unwrap();
    spec.series[1].values[0] = Some(9.0);
    let out = patch(&part, &spec).unwrap();
    assert_eq!(read(&out).unwrap(), spec);
    assert!(out.contains(&format!("<c:xVal><c:numLit><c:formatCode>0.0</c:formatCode>{}</c:numLit></c:xVal>", points(&["10", "20"]))), "{out}");
    // One list of X values for both, or a workbook with one column of them, would lose the second's.
    spec.categories[0] = "3".into();
    assert!(patch(&part, &spec).is_err());
    let mut more = read(&part).unwrap();
    more.series.push(SeriesSpec { name: "Third".into(), values: vec![Some(1.0), Some(2.0)], ..Default::default() });
    assert!(patch(&part, &more).is_err());
    assert!(bind_workbook(&out, "rId2").is_err());
}

#[test]
fn number_formats_and_dates_stay() {
    let days = numbers("cat", "Sheet1!$A$2:$A$3", "m/d/yyyy", &["45123", "45124"]);
    let shares = numbers("val", "Sheet1!$B$2:$B$3", "0%", &["0.25", "0.5"]);
    let part = part(&chart("lineChart", &series(0, &(days.clone() + &shares))));
    let out = titled(&part);
    assert!(out.contains(&days) && out.contains(&shares), "{out}");
    // New values and new days are written in the formats the old ones had.
    let mut spec = read(&part).unwrap();
    spec.series[0].values[1] = Some(0.75);
    spec.categories[1] = "45125".into();
    let out = patch(&part, &spec).unwrap();
    assert_eq!(read(&out).unwrap(), spec);
    for (code, values) in [("m/d/yyyy", ["45123", "45125"]), ("0%", ["0.25", "0.75"])] {
        assert!(out.contains(&format!("<c:numLit><c:formatCode>{code}</c:formatCode>{}</c:numLit>", points(&values))), "{out}");
    }
    let bound = bind_workbook(&out, "rId2").unwrap();
    assert_eq!(read(&bound).unwrap(), spec);
    assert!(bound.contains(&numbers("cat", "Sheet1!$A$2:$A$3", "m/d/yyyy", &["45123", "45125"])), "{bound}");
    // Days no longer numbers are texts.
    spec.categories = vec!["Mon".into(), "Tue".into()];
    assert_eq!(read(&patch(&part, &spec).unwrap()).unwrap(), spec);
}

#[test]
fn categories_in_two_levels_are_read_and_stay() {
    let levels = format!(
        "<c:cat><c:multiLvlStrRef><c:f>Sheet1!$A$2:$B$3</c:f><c:multiLvlStrCache><c:ptCount val=\"2\"/><c:lvl>{}</c:lvl><c:lvl>{}</c:lvl></c:multiLvlStrCache></c:multiLvlStrRef></c:cat>",
        r#"<c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt>"#, r#"<c:pt idx="0"><c:v>2026</c:v></c:pt>"#
    );
    let part = part(&chart("barChart", &series(0, &(levels.clone() + &numbers("val", "Sheet1!$C$2:$C$3", "General", &["1", "2"])))));
    assert_eq!(read(&part).unwrap().categories, ["Q1", "Q2"]);
    assert!(titled(&part).contains(&levels));
    let mut spec = read(&part).unwrap();
    spec.series[0].values[0] = Some(3.0);
    let out = patch(&part, &spec).unwrap();
    assert!(out.contains(&levels) && read(&out).unwrap() == spec, "{out}");
    assert!(bind_workbook(&out, "rId2").is_err());
    spec.categories[0] = "Q3".into();
    assert!(patch(&part, &spec).is_err());
}

#[test]
fn a_series_gets_no_source_its_type_does_not_have() {
    let xy = numbers("xVal", "Sheet1!$A$2:$A$3", "General", &["1", "2"]) + &numbers("yVal", "Sheet1!$B$2:$B$3", "General", &["5", "6"]);
    let bubble = titled(&part(&chart("bubbleChart", &series(0, &(xy.clone() + &numbers("bubbleSize", "Sheet1!$C$2:$C$3", "General", &["3", "4"]))))));
    assert!(!bubble.contains("<c:cat>") && !bubble.contains("<c:val>") && bubble.contains("<c:bubbleSize>"), "{bubble}");
    let columns = texts("cat", "Sheet1!$A$2:$A$3", &["Q1", "Q2"]) + &numbers("val", "Sheet1!$B$2:$B$3", "General", &["5", "6"]);
    let mixed = titled(&part(&(chart("barChart", &series(0, &columns)) + &chart("scatterChart", &series(1, &xy)))));
    assert_eq!((mixed.matches("<c:cat>").count(), mixed.matches("<c:xVal>").count()), (1, 1), "{mixed}");
}

#[test]
fn a_long_series_keeps_the_points_that_are_not_described() {
    let values: Vec<String> = (0..10_001).map(|i| i.to_string()).collect();
    let values: Vec<&str> = values.iter().map(String::as_str).collect();
    let part = part(&chart("lineChart", &series(0, &numbers("val", "Sheet1!$B$2:$B$10002", "General", &values))));
    assert!(titled(&part).contains(r#"<c:pt idx="10000"><c:v>10000</c:v></c:pt>"#));
    let mut spec = read(&part).unwrap();
    spec.series[0].values[0] = Some(5.0);
    assert!(patch(&part, &spec).is_err());
    assert!(bind_workbook(&part, "rId2").is_err());
}

#[test]
fn another_type_keeps_the_cells() {
    let data = texts("cat", "Sheet1!$A$2:$A$3", &["1", "2"]) + &numbers("val", "Sheet1!$B$2:$B$3", "0%", &["0.1", "0.2"]);
    let part = part(&chart("barChart", &series(0, &data)));
    let mut spec = read(&part).unwrap();
    spec.kind = ChartKind::Line;
    let out = patch(&part, &spec).unwrap();
    assert!(out.contains(&data) && out.contains("<c:f>Sheet1!$B$1</c:f>") && out.contains("externalData"), "{out}");
    // The categories of a scatter chart are its X values: numbers, from the same cells.
    spec.kind = ChartKind::Scatter;
    let out = patch(&part, &spec).unwrap();
    assert!(out.contains(&numbers("xVal", "Sheet1!$A$2:$A$3", "General", &["1", "2"])), "{out}");
    assert!(out.contains(&numbers("yVal", "Sheet1!$B$2:$B$3", "0%", &["0.1", "0.2"])), "{out}");
}
