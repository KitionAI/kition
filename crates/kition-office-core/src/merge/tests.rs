// Copied from kition-sdk crates/kition-office-core/src/merge/tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
use super::*;

/// A small part of what a text document is made of.
fn grammar() -> Grammar {
    Grammar::new()
        .lists("w:document w:body w:p w:r w:tbl w:tr w:tc")
        .last("w:ext")
        .props("w:styles w:style w:pPr w:rPr w:sectPr")
        .text("w:t")
        .signs("w:tab")
        .objects("w:drawing")
        .ends("w:p w:tr w:tc")
        .silent("w:pPr w:rPr")
        .single("w:body w:pPr w:rPr w:sectPr")
        .goes("w:sectPr")
        .head("w:p", "w:pPr")
        .head("w:r", "w:rPr")
        .keys("w:style", "w:styleId")
        .order("w:rPr", "w:b w:i w:color w:sz w:lang")
        .order("w:pPr", "w:own w:jc")
        .volatile("w:bookmarkStart w:bookmarkEnd", "w:id")
        .identity("w:bookmarkStart", "", "w:name")
        .range("w:bookmarkStart", "w:bookmarkEnd", "w:id")
}

fn document(body: &str) -> String {
    format!("<w:document xmlns:w=\"W\" xmlns:r=\"R\"><w:body>{body}</w:body></w:document>")
}

fn body(text: &str) -> &str {
    text.split_once("<w:body>").and_then(|(_, rest)| rest.split_once("</w:body>")).map(|(body, _)| body).unwrap_or(text)
}

/// The body of the merged document of these three.
fn merged(file: &str, base: &str, now: &str) -> String {
    let none = Leads::new();
    let out = merge(&document(file), &document(base), &document(now), [&none, &none, &none], &grammar()).unwrap();
    assert!(out.new.is_empty());
    body(&out.text).to_owned()
}

/// Three paragraphs as another program wrote them, and as the kit does.
const FILE: &str = "<w:p w:rsid=\"1\"><w:r><w:rPr><w:lang w:val=\"en\"/></w:rPr><w:t>One</w:t></w:r></w:p>\
    <w:p w:rsid=\"2\"><w:pPr><w:own/><w:jc w:val=\"left\"/></w:pPr><w:r w:rsid=\"3\"><w:rPr><w:lang w:val=\"en\"/></w:rPr><w:t>Tw</w:t></w:r><w:proof/><w:r><w:t>o</w:t></w:r></w:p>\
    <w:p w:rsid=\"4\"><w:r><w:t>Three</w:t></w:r></w:p>";
const BASE: &str = "<w:p><w:r><w:t>One</w:t></w:r></w:p>\
    <w:p><w:pPr><w:jc w:val=\"left\"/></w:pPr><w:r><w:t>Two</w:t></w:r></w:p>\
    <w:p><w:r><w:t>Three</w:t></w:r></w:p>";

/// The paragraph `nth` of [`FILE`].
fn third(nth: usize) -> &'static str {
    elements(FILE, 0, FILE.len()).get(nth).map(|tag| &FILE[tag.start..tag.end]).unwrap()
}

#[test]
fn what_nobody_changed_is_the_files_text() {
    assert_eq!(merged(FILE, BASE, BASE), FILE);
    // The kit joins the runs the file has apart: a change elsewhere leaves them so.
    let now = BASE.replace("Three", "Four");
    let out = merged(FILE, BASE, &now);
    assert_eq!(out, FILE.replace("Three", "Four"));
}

#[test]
fn a_changed_run_keeps_the_properties_the_kit_does_not_know() {
    let now = BASE.replace("<w:t>One", "<w:rPr><w:b/><w:sz w:val=\"20\"/></w:rPr><w:t>Once");
    let own = "<w:p w:rsid=\"1\"><w:r><w:rPr><w:b/><w:sz w:val=\"20\"/><w:lang w:val=\"en\"/></w:rPr><w:t>Once</w:t></w:r></w:p>";
    assert_eq!(merged(FILE, BASE, &now), FILE.replace(third(0), own));
}

#[test]
fn a_paragraph_comes_goes_and_moves_without_the_others() {
    let [one, two, three] = [
        "<w:p><w:r><w:t>One</w:t></w:r></w:p>",
        "<w:p><w:pPr><w:jc w:val=\"left\"/></w:pPr><w:r><w:t>Two</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Three</w:t></w:r></w:p>",
    ];
    assert_eq!([one, two, three].concat(), BASE);
    let new = "<w:p><w:r><w:t>Quay</w:t></w:r></w:p>";
    assert_eq!(merged(FILE, BASE, &[one, new, two, three].concat()), [third(0), new, third(1), third(2)].concat());
    assert_eq!(merged(FILE, BASE, &[one, three].concat()), [third(0), third(2)].concat());
    assert_eq!(merged(FILE, BASE, &[two, three, one].concat()), [third(1), third(2), third(0)].concat());
    assert_eq!(merged(FILE, BASE, ""), "");
    assert_eq!(merged("", "", new), new);
}

#[test]
fn a_paragraph_that_was_split_gives_both_what_it_had() {
    let now = BASE.replace(
        "<w:r><w:t>Two</w:t></w:r></w:p>",
        "<w:r><w:t>T</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val=\"left\"/></w:pPr><w:r><w:t>wo</w:t></w:r></w:p>",
    );
    let out = merged(FILE, BASE, &now);
    assert!(out.starts_with(third(0)) && out.ends_with(third(2)), "{out}");
    assert_eq!(out.matches("<w:pPr><w:own/><w:jc w:val=\"left\"/></w:pPr>").count(), 2, "{out}");
}

#[test]
fn properties_taken_away_leave_those_only_the_file_knows() {
    let now = BASE.replace("<w:pPr><w:jc w:val=\"left\"/></w:pPr>", "");
    assert_eq!(merged(FILE, BASE, &now), FILE.replace("<w:jc w:val=\"left\"/>", ""));
    // Where there are none, the element goes too.
    let file = FILE.replace("<w:own/>", "");
    assert_eq!(merged(&file, BASE, &now), file.replace("<w:pPr><w:jc w:val=\"left\"/></w:pPr>", ""));
}

#[test]
fn what_only_the_file_has_stays_in_its_place() {
    let run = |inside: &str| format!("<w:r>{inside}</w:r>");
    let paragraph = |inside: &str| format!("<w:p>{inside}</w:p>");
    let (one, two) = (run("<w:t>One</w:t>"), run("<w:t>Two</w:t>"));
    // An extension stands last, also after what is new.
    let file = paragraph(&format!("{one}<w:proof/><w:ext/>"));
    assert_eq!(merged(&file, &paragraph(&one), &paragraph(&(one.clone() + &two))), paragraph(&format!("{one}<w:proof/>{two}<w:ext/>")));
    // The first properties of the kit's join those the file had, which stay when all else goes.
    let file = paragraph(&format!("<w:pPr><w:own/></w:pPr><w:proof/>{one}"));
    let now = paragraph(&format!("<w:pPr><w:jc/></w:pPr>{one}"));
    assert_eq!(merged(&file, &paragraph(&one), &now), paragraph(&format!("<w:pPr><w:own/><w:jc/></w:pPr><w:proof/>{one}")));
    assert_eq!(merged(&file, &paragraph(&one), &paragraph("")), paragraph("<w:pPr><w:own/></w:pPr>"));
}

#[test]
fn attributes_are_merged_one_by_one() {
    let row = |attributes: &str, text: &str| format!("<w:tbl><w:tr{attributes}><w:tc><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc></w:tr></w:tbl>");
    let file = row(" a='1' b=\"2.0\" own=\"x\" c=\"3\"", "A");
    let base = row(" a=\"1\" b=\"2\" c=\"3\" d=\"4\"", "A");
    // `b` changed, `c` went, `d` is what the kit says of every row, `e` is new.
    let out = merged(&file, &base, &row(" a=\"1\" b=\"5\" d=\"4\" e='&quot;6\"'", "A"));
    assert_eq!(out, row(" a='1' b=\"5\" own=\"x\" e='&quot;6\"'", "A"));
}

#[test]
fn a_file_on_lines_of_its_own_stays_so() {
    let file = "\n  <w:p>\n    <w:r><w:t>One</w:t></w:r>\n  </w:p>\n  <w:p/>\n  <w:p>\n    <w:r><w:t>Two</w:t></w:r>\n  </w:p>\n";
    let base = "<w:p><w:r><w:t>One</w:t></w:r></w:p><w:p/><w:p><w:r><w:t>Two</w:t></w:r></w:p>";
    assert_eq!(merged(file, base, &base.replace("Two", "Six")), file.replace("Two", "Six"));
}

#[test]
fn a_mark_whose_other_half_went_goes_too() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let mark = |half: &str, id: u8, name: &str| format!("<w:bookmark{half} w:id=\"{id}\"{name}/>");
    let paragraph = |inside: String| format!("<w:p>{inside}</w:p>");
    // A mark the kit does not know goes over two paragraphs, of which the second goes.
    let file = [paragraph(mark("Start", 7, " w:name=\"x\"") + &run("One")), paragraph(run("Two") + &mark("End", 7, ""))].concat();
    let (one, two) = (paragraph(run("One")), paragraph(run("Two")));
    assert_eq!(merged(&file, &[&one[..], &two].concat(), &one), one);

    // Of two that begin together the second goes: the end that stays is the first one's.
    let both = |a: u8, b: u8| {
        mark("Start", a, " w:name=\"a\"") + &mark("Start", b, " w:name=\"b\"") + &run("One") + &mark("End", b, "") + &mark("End", a, "")
    };
    let now = paragraph(mark("Start", 0, " w:name=\"a\"") + &run("One") + &mark("End", 0, ""));
    let out = merged(&paragraph(both(4, 9)), &paragraph(both(0, 1)), &now);
    assert_eq!(out, paragraph(mark("Start", 4, " w:name=\"a\"") + &run("One") + &mark("End", 4, "")));

    // A half that is written anew has the id of the one that stays.
    let file = [mark("Start", 7, " w:name=\"x\""), paragraph(run("One Two") + &mark("End", 7, ""))].concat();
    let base = [mark("Start", 0, " w:name=\"x\""), paragraph(run("One Two") + &mark("End", 0, ""))].concat();
    let now = [mark("Start", 0, " w:name=\"x\""), paragraph(run("One")), paragraph(run("Two") + &mark("End", 0, ""))].concat();
    let out = merged(&file, &base, &now);
    assert!(out.contains(&mark("Start", 7, " w:name=\"x\"")) && out.contains(&mark("End", 7, "")), "{out}");

    // One the file never had the other half of is as it was.
    let file = paragraph(mark("Start", 7, " w:name=\"x\"") + &run("One"));
    assert_eq!(merged(&file, &one, &[&one[..], &two].concat()), file + &two);
}

#[test]
fn a_new_range_has_an_id_no_other_has() {
    let range = |id: u8, name: &str| format!("<w:bookmarkStart w:id=\"{id}\" w:name=\"{name}\"/><w:bookmarkEnd w:id=\"{id}\"/>");
    let paragraph = |inside: String| format!("<w:p>{inside}</w:p>");
    // The kit counts from nought, and its second is the file's first.
    let (file, base) = (paragraph(range(1, "x")), paragraph(range(0, "x")));
    let now = paragraph(range(0, "x") + &range(1, "y"));
    assert_eq!(merged(&file, &base, &now), paragraph(range(1, "x") + &range(2, "y")));

    // The ends of what the file has in something the kit does not write: neither goes alone.
    let none = Leads::new();
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let (start, end) = ("<w:bookmarkStart w:id=\"3\" w:name=\"x\"/>", "<w:bookmarkEnd w:id=\"3\"/>");
    let file = paragraph(format!("<w:p>{start}{}{end}</w:p>", run("One")));
    let base = paragraph(start.to_owned() + &run("One") + end);
    let now = paragraph(start.to_owned() + &run("One")) + &paragraph(end.to_owned());
    let out = merge(&document(&file), &document(&base), &document(&now), [&none, &none, &none], &grammar());
    assert!(out.as_ref().map_or_else(|odd| *odd == Odd::Halves, |out| halves(&out.text, &grammar()).is_empty()), "{out:?}");

    // One in another that both lose their ends.
    let file = [
        paragraph(format!("<w:bookmarkStart w:id=\"7\"><w:bookmarkStart w:id=\"8\"/></w:bookmarkStart>{}", run("One"))),
        paragraph(run("Two") + "<w:bookmarkEnd w:id=\"8\"/><w:bookmarkEnd w:id=\"7\"/>"),
    ];
    let (one, two) = (paragraph(run("One")), paragraph(run("Two")));
    assert_eq!(merged(&file.concat(), &[&one[..], &two].concat(), &one), one);
}

#[test]
fn a_section_that_no_longer_ends_leaves_nothing() {
    let paragraph = |inside: &str| format!("<w:p><w:pPr><w:own/>{inside}</w:pPr><w:r><w:t>One</w:t></w:r></w:p>");
    let end = "<w:sectPr w:rsid=\"1\"><w:own/><w:type/></w:sectPr>";
    let base = "<w:p><w:pPr><w:sectPr><w:type/></w:sectPr></w:pPr><w:r><w:t>One</w:t></w:r></w:p>";
    assert_eq!(merged(&paragraph(end), base, "<w:p><w:r><w:t>One</w:t></w:r></w:p>"), paragraph(""));
}

/// The table and the text of a drawing with this in it, merged.
fn drawn(file: &str, base: &str, now: &str) -> String {
    let none = Leads::new();
    let root = |inside: &str| format!("<a:txBody xmlns:a=\"A\" xmlns:r=\"R\">{inside}</a:txBody>");
    let out = merge(&root(file), &root(base), &root(now), [&none, &none, &none], &Grammar::drawing()).unwrap().text;
    out.split_once('>').and_then(|(_, rest)| rest.strip_suffix("</a:txBody>")).unwrap().to_owned()
}

#[test]
fn properties_stand_where_the_schema_has_them() {
    let run = |text: &str| format!("<a:r><a:t>{text}</a:t></a:r>");
    let paragraph = |inside: String| format!("<a:p>{inside}</a:p>");
    let [a, x, y] = ["A", "X", "Y"].map(run);
    let (first, last) = ("<a:pPr own=\"1\"/>", "<a:endParaRPr own=\"1\"/>");
    let out = drawn(&paragraph(format!("{first}{a}{last}")), &paragraph(a.clone()), &paragraph(format!("{x}{a}{y}")));
    assert_eq!(out, paragraph(format!("{first}{x}{a}{y}{last}")));

    // A cell has its properties behind its text.
    let cell = |text: &str, more: &str| format!("<a:tc><a:txBody>{}</a:txBody>{more}</a:tc>", paragraph(run(text)));
    let row = |cells: &[String]| format!("<a:tbl><a:tr>{}</a:tr></a:tbl>", cells.concat());
    let own = "<a:tcPr><a:noFill/></a:tcPr>";
    let out = drawn(&row(&[cell("One", own)]), &row(&[cell("One", "")]), &row(&[cell("On", ""), cell("Two", "")]));
    assert!(!out.contains("<a:tc><a:tcPr"), "{out}");
    assert!(out.starts_with(&row(&[cell("On", own)]).replace("</a:tr></a:tbl>", "")), "{out}");
}

#[test]
fn of_what_excludes_each_other_the_new_one_stays() {
    let run = |inside: &str| format!("<a:p><a:r><a:rPr>{inside}</a:rPr><a:t>One</a:t></a:r></a:p>");
    let (pattern, plain, gradient) = ("<a:pattFill own=\"1\"/>", "<a:solidFill/>", "<a:gradFill/>");
    // The kit does not read it, or reads something like it.
    let latin = "<a:latin/>";
    for base in ["", plain] {
        assert_eq!(drawn(&run(pattern), &run(base), &run(gradient)), run(gradient), "{base}");
        assert_eq!(drawn(&run(pattern), &run(base), &run(&(base.to_owned() + latin))), run(&(pattern.to_owned() + latin)), "{base}");
    }
    assert_eq!(drawn(&run(&(pattern.to_owned() + latin)), &run(&(plain.to_owned() + latin)), &run(latin)), run(latin));
}

#[test]
fn an_attribute_only_the_file_has_stays_without_its_neighbours() {
    let run = |properties: &str| format!("<a:p><a:r>{properties}<a:t>One</a:t></a:r></a:p>");
    let out = drawn(&run("<a:rPr lang=\"fr-FR\" b=\"1\"/>"), &run("<a:rPr b=\"1\"/>"), &run(""));
    assert_eq!(out, run("<a:rPr lang=\"fr-FR\"/>"));
}

#[test]
fn names_are_compared_as_they_read() {
    let none = Leads::new();
    let styles = |all: &str| format!("<w:styles xmlns:w=\"W\">{all}</w:styles>");
    let style = |id: &str| format!("<w:style w:styleId=\"{id}\"/>");
    let out = merge(&styles(&style("&#65;")), &styles(&style("A")), &styles(""), [&none, &none, &none], &grammar()).unwrap();
    assert_eq!(out.text, styles(""));
}

#[test]
fn a_merged_part_names_nothing_that_is_not_there() {
    let none = Leads::new();
    let odd = |file: &str, base: &str, now: &str| merge(&document(file), &document(base), &document(now), [&none, &none, &none], &grammar());
    let run = |space: &str, properties: &str, text: &str| format!("<w:r{space}>{properties}<w:t>{text}</w:t></w:r>");
    let paragraph = |inside: &str| format!("<w:p>{inside}</w:p>");
    // The half that is new has no properties of a namespace only the other half declares.
    let file = paragraph(&run(" xmlns:z=\"Z\"", "<w:rPr><z:x/></w:rPr>", "AB"));
    let now = paragraph(&(run("", "", "A") + &run("", "", "B")));
    let out = odd(&file, &paragraph(&run("", "", "AB")), &now).unwrap().text;
    assert!(named(&out), "{out}");
    // One attribute under two prefixes.
    let row = |attributes: &str, text: &str| paragraph(&run(attributes, "", text));
    let out = odd(&row(" xmlns:x=\"W\" x:rsid=\"1\"", "A"), &row(" w:rsid=\"1\"", "A"), &row(" w:rsid=\"2\"", "A"));
    assert_eq!(out, Err(Odd::Names));
    let texts = [
        ("<a:b xmlns:a=\"A\" xml:space=\"preserve\"><a:c xmlns:d=\"D\" d:e=\"1\"/><a:c/></a:b>", true),
        ("<a:b xmlns:a=\"A\"><a:c xmlns:d=\"D\"/><d:c/></a:b>", false),
        ("<a:b xmlns:a=\"A\"><a:c xmlns:d=\"D\"><d:e/></a:c><a:c d:e=\"1\"/></a:b>", false),
        ("<a:b xmlns:a=\"A\" xmlns:mc=\"M\" mc:Ignorable=\"a\"/>", true),
        ("<a:b xmlns:a=\"A\" xmlns:mc=\"M\" mc:Ignorable=\"a d\"/>", false),
        ("<mc:Choice xmlns:mc=\"M\" Requires=\"d\"/>", false),
        ("<a:b xmlns:a=\"A\" xmlns:r=\"R\" r:id=\"rId&#49;\"/>", false),
    ];
    for (text, sound) in texts {
        assert_eq!(named(text), sound, "{text}");
    }
}

#[test]
fn what_only_the_file_knows_is_not_written_without_end() {
    let none = Leads::new();
    let run = |properties: &str, text: &str| format!("<w:r>{properties}<w:t>{text}</w:t></w:r>");
    let paragraph = |inside: String| document(&format!("<w:p>{inside}</w:p>"));
    let large = format!("<w:rPr><w:own v=\"{}\"/></w:rPr>", "x".repeat(100_000));
    let letters = |last: &str| (0..200).map(|_| run("", "a")).collect::<String>() + &run("", last);
    let (file, base, now) = (paragraph(run(&large, &("a".repeat(200) + "b"))), paragraph(letters("b")), paragraph(letters("c")));
    assert_eq!(merge(&file, &base, &now, [&none, &none, &none], &grammar()), Err(Odd::Size));
}

#[test]
fn what_is_new_brings_its_relationships_and_namespaces() {
    let leads = |all: &[(&str, &str)]| all.iter().map(|(id, to)| ((*id).to_owned(), (*to).to_owned())).collect::<Leads>();
    let paragraph = |inside: &str| format!("<w:p><w:r>{inside}</w:r></w:p>");
    let root = |more: &str, body: String| {
        format!("<?xml version=\"1.0\"?>\r\n<w:document xmlns:w=\"W\" xmlns:r=\"R\"{more}><w:body>{body}</w:body></w:document>")
    };
    let file =
        root(" xmlns:mc=\"M\" xmlns:z=\"Z\" mc:Ignorable=\"z\"", paragraph("<w:drawing r:id=\"rId5\" z:n=\"1\"/>") + &paragraph("<w:t>A</w:t>"));
    let kits = " xmlns:mc=\"M\" xmlns:v=\"V\" xmlns:u=\"U\" mc:Ignorable=\"v u\"";
    let base = root(kits, paragraph("<w:drawing r:id=\"rId1\"/>") + &paragraph("<w:t>A</w:t>"));
    let more = paragraph("<w:drawing r:id=\"rId2\" v:n=\"1\"/>") + &paragraph("<w:drawing r:id=\"rId1\"/>");
    let now = root(kits, paragraph("<w:drawing r:id=\"rId1\"/>") + &paragraph("<w:t>A</w:t>") + &more);
    let known = leads(&[("rId1", "old.png")]);
    let out =
        merge(&file, &base, &now, [&leads(&[("rId5", "old.png")]), &known, &leads(&[("rId1", "old.png"), ("rId2", "new.png")])], &grammar()).unwrap();
    assert_eq!(out.new, BTreeMap::from([("rId1".to_owned(), "rId2".to_owned())]));
    assert_eq!(
        body(&out.text),
        body(&file).to_owned() + &paragraph("<w:drawing r:id=\"rId1\" v:n=\"1\"/>") + &paragraph("<w:drawing r:id=\"rId5\"/>")
    );
    assert!(
        out.text.starts_with(
            "<?xml version=\"1.0\"?>\r\n<w:document xmlns:w=\"W\" xmlns:r=\"R\" xmlns:mc=\"M\" xmlns:z=\"Z\" mc:Ignorable=\"z v\" xmlns:v=\"V\">"
        ),
        "{}",
        out.text
    );
}

#[test]
fn a_namespace_may_have_another_name_where_the_file_does_not_use_it() {
    let none = Leads::new();
    let root = |more: &str, inside: &str| format!("<w:document xmlns:w=\"W\"{more}><w:body><w:p><w:r>{inside}</w:r></w:p></w:body></w:document>");
    let kits = " xmlns:mc=\"M\" xmlns:v=\"V\" mc:Ignorable=\"v\"";
    let (base, now) = (root(kits, "<w:t>A</w:t>"), root(kits, "<w:t v:n=\"1\">B</w:t>"));
    let out = |file: &str| merge(file, &base, &now, [&none, &none, &none], &grammar()).map(|out| out.text);
    let file = root(" xmlns:ve=\"M\" ve:Ignorable=\"\" ve:PreserveAttributes=\"v:*\"", "<w:t>A</w:t>");
    let there = " xmlns:ve=\"M\" ve:Ignorable=\"v\" ve:PreserveAttributes=\"v:*\" xmlns:v=\"V\"";
    assert_eq!(out(&file), Ok(root(there, "<w:t v:n=\"1\">B</w:t>")));
    let file = root(" xmlns:ve=\"M\"", "<w:t>A</w:t><ve:AlternateContent/>");
    assert_eq!(out(&file), Err(Odd::Namespaces));
    // One namespace under two names, of which the kit has one.
    let file = root(" xmlns:x=\"W\"", "<w:t>A</w:t><x:tab/>");
    assert_eq!(out(&file), Err(Odd::Namespaces));
}

#[test]
fn styles_are_told_apart_by_their_names() {
    let none = Leads::new();
    let styles = |all: &[&str]| format!("<w:styles xmlns:w=\"W\">{}</w:styles>", all.concat());
    let style = |id: &str, inside: &str| format!("<w:style w:styleId=\"{id}\">{inside}</w:style>");
    let file = styles(&["<w:latent/>", &style("A", "<w:own/><w:rPr><w:sz w:val=\"20\"/></w:rPr>"), &style("B", "<w:own/>"), &style("C", "<w:own/>")]);
    let base = styles(&[&style("C", ""), &style("A", "<w:rPr><w:sz w:val=\"20\"/></w:rPr>"), &style("B", ""), &style("K", "")]);
    let now = styles(&[&style("C", ""), &style("A", "<w:rPr><w:sz w:val=\"24\"/></w:rPr>"), &style("N", ""), &style("K", "")]);
    let out = merge(&file, &base, &now, [&none, &none, &none], &grammar()).unwrap().text;
    // `B` went, `N` stands after what it follows in the kit's, `K` was never the file's.
    assert_eq!(out, styles(&["<w:latent/>", &style("A", "<w:own/><w:rPr><w:sz w:val=\"24\"/></w:rPr>"), &style("N", ""), &style("C", "<w:own/>")]));
}

#[test]
fn anchored_objects_are_told_apart_by_the_number_deep_in_them() {
    let grammar =
        Grammar::new().props("x:all x:cell x:page x:sp").identity("x:cell x:page", "x:nr", "id").choice("x:cell x:page").order("x:cell", "x:at x:sp");
    let none = Leads::new();
    let object = |anchor: &str, id: u32, own: &str, at: u32| {
        format!("<x:{anchor}{own}><x:at>{at}</x:at><x:sp><x:nv><x:nr id=\"{id}\"/></x:nv></x:sp></x:{anchor}>")
    };
    let all = |objects: &[String]| format!("<x:all xmlns:x=\"X\">{}</x:all>", objects.concat());
    let out =
        |file: &[String], base: &[String], now: &[String]| merge(&all(file), &all(base), &all(now), [&none, &none, &none], &grammar).unwrap().text;
    let theirs = [object("cell", 7, " own=\"1\"", 1), object("page", 3, " own=\"2\"", 2), object("cell", 5, " own=\"3\"", 3)];
    // The kit has them in an order of its own, and knows one kind of anchor.
    let base = [object("cell", 3, "", 2), object("cell", 5, "", 3), object("cell", 7, "", 1)];
    let now = [object("cell", 3, "", 2), object("cell", 7, "", 9), object("cell", 8, "", 4)];
    assert_eq!(out(&theirs, &base, &base), all(&theirs));
    let wanted = [object("cell", 7, " own=\"1\"", 9), object("cell", 8, "", 4), theirs[1].clone()];
    assert_eq!(out(&theirs, &base, &now), all(&wanted));
    // One in another anchor there is the kit's once it changed.
    let now = [object("cell", 3, "", 6), base[1].clone(), base[2].clone()];
    assert_eq!(out(&theirs, &base, &now), all(&[theirs[0].clone(), object("cell", 3, "", 6), theirs[2].clone()]));
}

/// The inside of a list of styles merged from these three.
fn style(file: &str, base: &str, now: &str) -> Result<String, Odd> {
    let grammar = Grammar::new()
        .props("w:styles w:borders")
        .lists("w:p w:link w:r")
        .text("w:t")
        .signs_by("w:note", "w:id")
        .refers("w:note", "w:id")
        .choice("w:start w:left")
        .choice("w:hidden w:semiHidden")
        .together("w:link", "r:id w:anchor");
    let whole = |inside: &str| format!("<w:styles xmlns:w=\"W\" xmlns:r=\"R\" xmlns:mc=\"M\">{inside}</w:styles>");
    let leads = |own: &[(&str, &str)]| own.iter().map(|(id, to)| ((*id).to_owned(), (*to).to_owned())).collect::<Leads>();
    let (theirs, own) = (leads(&[("rId7", "a.example")]), leads(&[("rId1", "a.example#old"), ("rId2", "b.example")]));
    let out = merge(&whole(file), &whole(base), &whole(now), [&theirs, &own, &own], &grammar)?;
    Ok(out.text.split_once("mc=\"M\">").and_then(|(_, rest)| rest.strip_suffix("</w:styles>")).unwrap().to_owned())
}

#[test]
fn two_words_for_one_thing_never_both_stay() {
    let red = "<w:borders><w:start w:color=\"red\" w:own=\"1\"/><w:own/></w:borders>";
    let [was, is] = ["red", "blue"].map(|color| format!("<w:borders><w:left w:color=\"{color}\"/></w:borders>"));
    assert_eq!(style(red, &was, &was).unwrap(), red);
    assert_eq!(style(red, &was, &is).unwrap(), "<w:borders><w:left w:color=\"blue\"/><w:own/></w:borders>");
    assert_eq!(style(red, &was, "<w:borders/>").unwrap(), "<w:borders><w:own/></w:borders>");
    // Said twice in the file.
    let hidden = "<w:hidden/><w:own/><w:semiHidden/>";
    assert_eq!(style(hidden, "<w:semiHidden/>", "<w:semiHidden/><w:b/>").unwrap(), "<w:hidden/><w:b/><w:own/><w:semiHidden/>");
    assert_eq!(style(hidden, "<w:semiHidden/>", "<w:b/>").unwrap(), "<w:b/><w:own/>");
}

#[test]
fn attributes_that_say_one_thing_change_together() {
    let link = |attributes: &str, text: &str| format!("<w:p><w:link {attributes}><w:r><w:t>{text}</w:t></w:r></w:link></w:p>");
    let file = link("r:id=\"rId7\" w:anchor=\"old\" w:tip=\"Here\"", "Site");
    let base = link("r:id=\"rId1\"", "Site");
    assert_eq!(style(&file, &base, &link("r:id=\"rId1\"", "Sites")).unwrap(), file.replace("Site", "Sites"));
    let away = style(&file, &base, &link("r:id=\"rId2\"", "Site")).unwrap();
    assert!(away.contains("w:tip") && !away.contains("w:anchor") && !away.contains("rId7"), "{away}");
}

#[test]
fn what_was_taken_out_is_not_pointed_at_again() {
    let notes = |ids: [&str; 2]| ids.map(|id| if id.is_empty() { String::new() } else { format!("<w:r><w:note w:id=\"{id}\"/></w:r>") }).concat();
    let part = |ids: [&str; 2]| format!("<w:p><w:r><w:t>One</w:t></w:r>{}</w:p>", notes(ids));
    // In the order of the file the note goes.
    assert_eq!(style(&part(["1", "2"]), &part(["1", "2"]), &part(["1", ""])).unwrap(), part(["1", ""]));
    // In another it may not be found.
    let out = style(&part(["2", "1"]), &part(["1", "2"]), &part(["1", ""]));
    assert!(out == Err(Odd::Gone) || out == Ok(part(["1", ""])), "{out:?}");
}

/// The rows of the merged sheet of these three.
fn rows(file: &str, base: &str, now: &str) -> Result<String, Odd> {
    let grammar = Grammar::new().props("sheet setup").single("setup").sorted("data row", "r").order("sheet", "setup data").order("setup", "own fit");
    let sheet = |rows: &str| format!("<sheet>{rows}</sheet>");
    let none = Leads::new();
    let out = merge(&sheet(file), &sheet(base), &sheet(now), [&none, &none, &none], &grammar)?;
    Ok(out.text.strip_prefix("<sheet>").and_then(|text| text.strip_suffix("</sheet>")).unwrap_or(&out.text).to_owned())
}

#[test]
fn rows_and_cells_stay_in_their_order() {
    let file = "<data><row r=\"1\" up=\"3\"><c r=\"A1\" own=\"1\"><v>1</v></c><c r=\"Z1\"><v>2</v></c><c r=\"AB1\" own=\"1\"/></row>\n\
        <row r=\"2\" ht=\"30\"/><row r=\"9\" ht=\"40\"/><row r=\"10\"><c r=\"A10\"><f>1+1</f></c></row></data>";
    let base = "<data><row r=\"1\"><c r=\"A1\"><v>1</v></c><c r=\"Z1\"><v>2</v></c></row><row r=\"10\"><c r=\"A10\"><f>1+1</f></c></row></data>";
    assert_eq!(rows(file, base, base).unwrap(), file);
    // One cell changed, one new between two others, one new after a cell only the file has.
    let now = base.replace("<c r=\"Z1\"><v>2</v></c>", "<c r=\"C1\"><v>5</v></c><c r=\"Z1\"><v>3</v></c><c r=\"AC1\"><v>6</v></c>");
    let wanted = file
        .replace("<c r=\"Z1\"><v>2</v></c>", "<c r=\"C1\"><v>5</v></c><c r=\"Z1\"><v>3</v></c>")
        .replace("<c r=\"AB1\" own=\"1\"/>", "<c r=\"AB1\" own=\"1\"/><c r=\"AC1\"><v>6</v></c>");
    assert_eq!(rows(file, base, &now).unwrap(), wanted);
    // New rows stand between those only the file has, and one of these takes what is new in it.
    let now = base.replace("<row r=\"10\">", "<row r=\"3\"><c r=\"A3\"/></row><row r=\"9\" s=\"4\"><c r=\"B9\"/></row><row r=\"10\">");
    let wanted = file.replace("<row r=\"9\" ht=\"40\"/>", "<row r=\"3\"><c r=\"A3\"/></row><row r=\"9\" ht=\"40\" s=\"4\"><c r=\"B9\"/></row>");
    assert_eq!(rows(file, base, &now).unwrap(), wanted);
    // So does what stands after the last of them.
    let noted = file.replace("</data>", "\n<!-- by hand --></data>");
    assert_eq!(rows(&noted, base, &now).unwrap(), wanted.replace("</data>", "\n<!-- by hand --></data>"));
    // A row that went goes with all that is in it.
    assert_eq!(rows(file, base, "<data><row r=\"10\"><c r=\"A10\"><f>1+1</f></c></row></data>").unwrap(), {
        let (_, rest) = file.split_once("\n").unwrap();
        format!("<data>\n{rest}")
    });
}

#[test]
fn rows_out_of_their_order_are_left_to_the_kit() {
    let base = "<data><row r=\"1\"/><row r=\"2\"/></data>";
    let now = "<data><row r=\"1\" s=\"1\"/><row r=\"2\"/></data>";
    for file in ["<data><row/><row r=\"2\"/></data>", "<data><row r=\"2\"/><row r=\"1\"/></data>", "<data><row r=\"1\"/><row r=\"1\"/></data>"] {
        assert_eq!(rows(file, base, now), Err(Odd::Order), "{file}");
    }
    for odd in ["01", "a1", "A", "", "1A", "-1"] {
        assert_eq!(rows(&format!("<data><row r=\"{odd}\"/></data>"), base, now), Err(Odd::Order), "{odd}");
    }
}

#[test]
fn properties_the_kit_had_nothing_to_say_in_take_what_is_new() {
    let file = "<setup dpi=\"600\"><own/></setup><data/>";
    assert_eq!(
        rows(file, "<data/>", "<setup wide=\"1\"><fit/></setup><data/>").unwrap(),
        "<setup dpi=\"600\" wide=\"1\"><own/><fit/></setup><data/>"
    );
}

#[test]
fn a_kit_finds_the_elements_of_a_part() {
    let text = "<a>\n<b c=\"1\"><d/></b><!-- <e/> --><b/></a>";
    let root = elements_in(text, 0..text.len());
    let inside = elements_in(text, root[0].inside());
    assert_eq!(inside.iter().map(|one| &text[one.whole()]).collect::<Vec<_>>(), ["<b c=\"1\"><d/></b>", "<b/>"]);
    assert_eq!((inside[0].attribute("c"), &text[inside[0].inside()], &text[inside[1].inside()]), (Some("1"), "<d/>", ""));
}

#[test]
fn what_does_not_fit_is_left_to_the_kit() {
    let none = Leads::new();
    let odd = |file: &str, base: &str, now: &str| merge(file, base, now, [&none, &none, &none], &grammar()).err();
    let (base, now) = (document("<w:p/>"), document("<w:p/><w:p/>"));
    assert_eq!(odd(&document("<w:p/>"), &base, &now), None);
    assert_eq!(odd(&document("<w:p>"), &base, &now), Some(Odd::Unreadable));
    assert_eq!(odd(&("<?xml version=\"1.0\" encoding=\"GBK\"?>".to_owned() + &base), &base, &now), Some(Odd::Unreadable));
    assert_eq!(odd(&("\u{feff}<?xml version='1.0' encoding='utf-8'?>".to_owned() + &base), &base, &now), None);
    assert_eq!(odd("<w:other xmlns:w=\"W\"/>", &base, &now), Some(Odd::Root));
    assert_eq!(odd("<x:document xmlns:x=\"W\"><x:body/></x:document>", &base, &now), Some(Odd::Namespaces));
    assert_eq!(odd("<w:document xmlns:w=\"S\"><w:body/></w:document>", &base, &now), Some(Odd::Namespaces));
}

#[test]
fn an_element_that_gives_a_prefix_another_meaning_is_taken_whole() {
    let paragraph = |space: &str, text: &str| format!("<w:p{space}><w:r><w:t>{text}</w:t></w:r></w:p>");
    let file = paragraph(" xmlns:r=\"Q\" own=\"1\"", "One") + &paragraph(" xmlns:q=\"Q\" own=\"2\"", "Two");
    let base = paragraph("", "One") + &paragraph("", "Two");
    let now = paragraph("", "Once") + &paragraph("", "Twice");
    assert_eq!(merged(&file, &base, &now), paragraph("", "Once") + &paragraph(" xmlns:q=\"Q\" own=\"2\"", "Twice"));
}

/// A long part is looked into without asking first whether it changed at all, and there an id may
/// lead somewhere else than it did.
#[test]
fn a_long_part_whose_ids_were_given_anew_is_the_files_but_for_what_changed() {
    let leads = |all: &[(&str, &str)]| all.iter().map(|(id, to)| ((*id).to_owned(), (*to).to_owned())).collect::<Leads>();
    let part = |more: &str, id: &dyn Fn(usize) -> &'static str| {
        let paragraph = |i: usize| format!("<w:p{more}><w:r{more}><w:drawing r:embed=\"{}\"/><w:t>Picture {i}</w:t></w:r></w:p >", id(i));
        document(&(0..600).map(paragraph).collect::<String>())
    };
    let (theirs, was) = (leads(&[("rId7", "old.png")]), leads(&[("rId1", "old.png")]));
    let (file, base) = (part(" w:rsid=\"1\"", &|_| "rId7"), part("", &|_| "rId1"));
    assert!(base.len() > 2 * LONG);

    // Each picture is the one it was, under another id.
    let out = merge(&file, &base, &part("", &|_| "rId2"), [&theirs, &was, &leads(&[("rId2", "old.png")])], &grammar()).unwrap();
    assert_eq!((out.text, out.new.len()), (file.clone(), 0));

    // One is new and has the id the others had: they are written otherwise and say the same, it is
    // written the same as before and does not.
    let is = leads(&[("rId1", "new.png"), ("rId2", "old.png")]);
    let out = merge(&file, &base, &part("", &|i| if i == 5 { "rId1" } else { "rId2" }), [&theirs, &was, &is], &grammar()).unwrap();
    assert_eq!(out.text, part(" w:rsid=\"1\"", &|i| if i == 5 { "rId1" } else { "rId7" }));
    assert_eq!(out.new, BTreeMap::from([("rId1".to_owned(), "rId1".to_owned())]));
}

#[test]
fn a_new_value_leaves_what_else_is_said_of_it() {
    let grammar = grammar().values("w:name");
    let part = |more: &str, value: &str| format!("<w:styles xmlns:w=\"W\"><w:name w:id=\"1\"{more}>{value}</w:name></w:styles>");
    let none = Leads::new();
    let merged = |now: &str| merge(&part(" w:note=\"Ours\"", "A&amp;B"), &part(" w:on=\"0\"", "A&amp;B"), now, [&none; 3], &grammar).unwrap().text;
    assert_eq!(merged(&part(" w:on=\"0\"", "A")), part(" w:note=\"Ours\"", "A"));
    assert_eq!(merged(&part(" w:on=\"1\"", "A&amp;B")), part(" w:note=\"Ours\" w:on=\"1\"", "A&amp;B"));
}

/// How long the longest list is that stands in both, in order.
fn longest(a: &[u32], b: &[u32]) -> usize {
    let mut best = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            best[i + 1][j + 1] = if x == y { best[i][j] + 1 } else { best[i][j + 1].max(best[i + 1][j]) };
        }
    }
    best[a.len()][b.len()]
}

#[test]
fn two_lists_are_compared_as_well_as_can_be() {
    // Numbers that look like chance, the same in every run.
    let mut seed = 7u32;
    let mut next = |below: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % below
    };
    let in_order = |pairs: &[(usize, usize)], a: &[u32], b: &[u32]| {
        assert!(pairs.iter().all(|(x, y)| a[*x] == b[*y]));
        assert!(pairs.windows(2).all(|two| two[0].0 < two[1].0 && two[0].1 < two[1].1));
    };
    for _ in 0..400 {
        let letters = 1 + next(6);
        let mut list = || (0..next(14)).map(|_| next(letters)).collect::<Vec<u32>>();
        let (a, b) = (list(), list());
        let pairs = common(&a, &b);
        in_order(&pairs, &a, &b);
        assert_eq!(pairs.len(), longest(&a, &b), "{a:?} {b:?}");
        in_order(&by_the_rare(&a, &b), &a, &b);
    }
    // Too different for that: what each has once still says where they meet.
    let a: Vec<u32> = (0..6000).collect();
    let b: Vec<u32> = (0..6000).map(|i| if i % 3 == 0 { i } else { i + 10_000 }).collect();
    let pairs = common(&a, &b);
    in_order(&pairs, &a, &b);
    assert_eq!(pairs.len(), 2000);
}
