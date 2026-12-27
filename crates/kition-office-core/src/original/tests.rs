// Copied from kition-sdk crates/kition-office-core/src/original/tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
use super::*;

const LIMITS: Limits = Limits { total: 1 << 20, parts: 100 };
const TYPE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn package(parts: &[(&str, String)]) -> Parts {
    let mut out = Parts::default();
    for (name, body) in parts {
        out.put(name, body.clone().into_bytes());
    }
    out
}

/// A relationships part: id, last word of the type, target; a target with `://` is outside.
fn rels(all: &[(&str, &str, &str)]) -> String {
    let one = |(id, kind, target): &(&str, &str, &str)| {
        let mode = if target.contains("://") { " TargetMode=\"External\"" } else { "" };
        format!("<Relationship Id=\"{id}\" Type=\"{TYPE}/{kind}\" Target=\"{target}\"{mode}/>")
    };
    format!("<Relationships xmlns=\"r\">{}</Relationships>", all.iter().map(one).collect::<String>())
}

fn types(names: &[(&str, &str)]) -> String {
    let one = |(name, kind): &(&str, &str)| format!("<Override PartName=\"/{name}\" ContentType=\"app/{kind}+xml\"/>");
    format!(
        "<Types xmlns=\"t\"><Default Extension=\"rels\" ContentType=\"{RELATIONSHIPS}\"/><Default Extension=\"png\" ContentType=\"image/png\"/>{}</Types>",
        names.iter().map(one).collect::<String>()
    )
}

/// A deck of two slides as another program wrote it: attributes the kit does not know, a tag part
/// of the first slide's, and a link on the second.
fn file() -> Parts {
    package(&[
        (CONTENT_TYPES, types(&[("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("tags/tag1.xml", "tag")])),
        ("_rels/.rels", rels(&[("rId1", "officeDocument", "deck.xml")])),
        ("deck.xml", "<?xml version=\"1.0\"?>\r\n<deck saved='x'><s id=\"rId7\"/><s id=\"rId8\"/></deck>".into()),
        ("_rels/deck.xml.rels", rels(&[("rId7", "slide", "slides/slide1.xml"), ("rId8", "slide", "/slides/slide2.xml")])),
        ("slides/slide1.xml", "<slide dirty=\"0\"><t lang=\"en\">One</t><tags id=\"rId3\"/></slide>".into()),
        ("slides/_rels/slide1.xml.rels", rels(&[("rId2", "image", "../media/image5.png"), ("rId3", "tags", "../tags/tag1.xml")])),
        ("slides/slide2.xml", "<slide dirty=\"0\"><t lang=\"en\">Two</t></slide>".into()),
        ("slides/_rels/slide2.xml.rels", rels(&[("rId4", "hyperlink", "https://example.org/old")])),
        ("media/image5.png", "PNG".into()),
        ("tags/tag1.xml", "<tag n=\"1\"/>".into()),
    ])
}

/// What the kit writes for it: its own words for the same, and no tag part.
fn written() -> Parts {
    package(&[
        (CONTENT_TYPES, types(&[("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide")])),
        ("_rels/.rels", rels(&[("rId1", "officeDocument", "deck.xml")])),
        ("deck.xml", "<deck><s id=\"rId1\"/><s id=\"rId2\"/></deck>".into()),
        ("_rels/deck.xml.rels", rels(&[("rId1", "slide", "slides/slide1.xml"), ("rId2", "slide", "slides/slide2.xml")])),
        ("slides/slide1.xml", "<slide><t>One</t></slide>".into()),
        ("slides/_rels/slide1.xml.rels", rels(&[("rId1", "image", "../media/image5.png")])),
        ("slides/slide2.xml", "<slide><t>Two</t></slide>".into()),
        ("slides/_rels/slide2.xml.rels", rels(&[("rId1", "hyperlink", "https://example.org/old")])),
        ("media/image5.png", "PNG".into()),
    ])
}

fn put(parts: &mut Parts, name: &str, body: &str) {
    parts.put(name, body.as_bytes().to_vec());
}

fn restored(original: &Parts, base: &Parts, now: &Parts) -> Restored {
    restore(original, base, now, &Rules { never: &["calcChain"], own: &BTreeSet::new(), grammar: |_| None })
}

fn same(a: &Parts, b: &Parts, name: &str) -> bool {
    a.get(name).is_some() && a.get(name) == b.get(name)
}

#[test]
fn a_document_nobody_changed_is_the_file_part_for_part() {
    let out = restored(&file(), &written(), &written());
    assert!(out.own.is_empty(), "{:?}", out.own);
    for name in file().names() {
        assert!(same(&out.parts, &file(), name), "{name}");
    }
    assert!(out.parts.alike(&file()) && !out.parts.alike(&written()));
}

#[test]
fn one_changed_slide_leaves_the_other_with_all_it_refers_to() {
    let mut now = written();
    put(&mut now, "slides/slide2.xml", "<slide><t>Second</t></slide>");
    let out = restored(&file(), &written(), &now);
    assert_eq!(out.own, BTreeMap::from([("slides/slide2.xml".to_owned(), Why::Changed)]));
    assert!(same(&out.parts, &now, "slides/slide2.xml") && same(&out.parts, &now, "slides/_rels/slide2.xml.rels"));
    // The tag part the kit does not know comes with the slide that names it.
    for name in ["deck.xml", "slides/slide1.xml", "slides/_rels/slide1.xml.rels", "tags/tag1.xml"] {
        assert!(same(&out.parts, &file(), name), "{name}");
    }
}

#[test]
fn a_new_address_of_a_link_is_a_change_though_the_slide_reads_the_same() {
    let mut now = written();
    put(&mut now, "slides/_rels/slide2.xml.rels", &rels(&[("rId1", "hyperlink", "https://example.org/new")]));
    let out = restored(&file(), &written(), &now);
    assert_eq!(out.own.get("slides/slide2.xml"), Some(&Why::Relationships));
    assert!(same(&out.parts, &now, "slides/_rels/slide2.xml.rels"));
}

#[test]
fn comments_come_and_go_beside_a_slide_that_stays_the_files() {
    // The slide does not say that it has comments: its relationships do.
    let kinds = [("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("notes/n1.xml", "notes")];
    let noted = |mut parts: Parts, id: &str, tags: bool| {
        let mut all = vec![("rId1", "image", "../media/image5.png"), (id, "notes", "../notes/n1.xml")];
        let mut kinds = kinds.to_vec();
        if tags {
            all.push(("rId3", "tags", "../tags/tag1.xml"));
            kinds.push(("tags/tag1.xml", "tag"));
        }
        put(&mut parts, "slides/_rels/slide1.xml.rels", &rels(&all));
        put(&mut parts, "notes/n1.xml", "<notes>Look</notes>");
        put(&mut parts, CONTENT_TYPES, &types(&kinds));
        parts
    };
    let out = restored(&file(), &written(), &noted(written(), "rId2", false));
    assert_eq!(out.own, BTreeMap::from([("notes/n1.xml".to_owned(), Why::New)]));
    assert!(same(&out.parts, &file(), "slides/slide1.xml"));
    // `rId2` is the picture's in the file.
    let all = relationships(&out.parts, "slides/slide1.xml").unwrap();
    let all: Vec<(&str, &str)> = all.iter().map(|one| (one.id.as_str(), one.target.as_str())).collect();
    assert_eq!(all, [("rId2", "media/image5.png"), ("rId3", "tags/tag1.xml"), ("rId1", "notes/n1.xml")]);
    // Taken away again: the file has them under another id.
    let old = noted(file(), "rId9", true);
    let out = restored(&old, &noted(written(), "rId2", false), &written());
    assert!(out.kept.contains("slides/slide1.xml") && out.parts.get("notes/n1.xml").is_none());
    assert_eq!(relationships(&out.parts, "slides/slide1.xml").unwrap().len(), 2);
    // A file whose slide says it does not let it go.
    let mut says = old.clone();
    put(&mut says, "slides/slide1.xml", "<slide><t>One</t><tags id=\"rId3\"/><notes id='rId9'/></slide>");
    let out = restored(&says, &noted(written(), "rId2", false), &written());
    assert_eq!(out.own.get("slides/slide1.xml"), Some(&Why::Dangling));
}

#[test]
fn a_new_part_is_the_kits_and_the_table_of_types_names_every_part() {
    let mut now = written();
    put(&mut now, "slides/slide3.xml", "<slide><t>Three</t></slide>");
    put(&mut now, "deck.xml", "<deck><s id=\"rId1\"/><s id=\"rId2\"/><s id=\"rId3\"/></deck>");
    put(
        &mut now,
        "_rels/deck.xml.rels",
        &rels(&[("rId1", "slide", "slides/slide1.xml"), ("rId2", "slide", "slides/slide2.xml"), ("rId3", "slide", "slides/slide3.xml")]),
    );
    put(
        &mut now,
        CONTENT_TYPES,
        &types(&[("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("slides/slide3.xml", "slide")]),
    );
    let out = restored(&file(), &written(), &now);
    assert_eq!(out.own, BTreeMap::from([("deck.xml".to_owned(), Why::Changed), ("slides/slide3.xml".to_owned(), Why::New)]));
    let table = Types::read(&out.parts).unwrap();
    assert!(table.is("tags/tag1.xml", "app/tag+xml") && table.is("slides/slide3.xml", "app/slide+xml"));
}

#[test]
fn a_kit_that_names_parts_its_own_way_gets_the_files_until_they_change() {
    // The kit calls the picture image1.png, and adds a part the file does without.
    let mut base = written();
    let picture = base.take("media/image5.png").unwrap();
    base.put("media/image1.png", picture);
    put(&mut base, "view.xml", "<view/>");
    put(&mut base, "slides/_rels/slide1.xml.rels", &rels(&[("rId1", "image", "../media/image1.png"), ("rId2", "view", "../view.xml")]));
    let kinds = [("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("view.xml", "view")];
    put(&mut base, CONTENT_TYPES, &types(&kinds));
    let out = restored(&file(), &base, &base);
    assert!(out.own.is_empty() && out.parts.alike(&file()), "{:?}", out.own);
    // Another picture under the kit's name: the file's slide would show the old one.
    let mut now = base.clone();
    put(&mut now, "media/image1.png", "ANOTHER");
    let out = restored(&file(), &base, &now);
    assert_eq!(out.own.get("slides/slide1.xml"), Some(&Why::Names));
    assert_eq!(out.own.get("media/image1.png"), Some(&Why::New));
    assert!(out.parts.get("media/image5.png").is_none() && out.kept.contains("slides/slide2.xml"));
    // The reader mended the picture: the kit's stands, and the slide that shows it.
    let own = BTreeSet::from(["media/image1.png".to_owned()]);
    let out = restore(&file(), &base, &base, &Rules { never: &[], own: &own, grammar: |_| None });
    assert_eq!(out.own.get("slides/slide1.xml"), Some(&Why::Names));
    assert!(same(&out.parts, &base, "media/image1.png") && out.kept.contains("slides/slide2.xml"));
}

#[test]
fn a_new_part_under_a_name_of_the_files_is_not_taken_for_it() {
    // The kit knows no tags, and a new part of its own happens to be called tags/tag1.xml.
    let mut now = written();
    let links = rels(&[("rId1", "hyperlink", "https://example.org/old"), ("rId2", "other", "../tags/tag1.xml")]);
    put(&mut now, "slides/_rels/slide2.xml.rels", &links);
    put(&mut now, "tags/tag1.xml", "<other/>");
    put(
        &mut now,
        CONTENT_TYPES,
        &types(&[("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("tags/tag1.xml", "other")]),
    );
    let out = restored(&file(), &written(), &now);
    assert_eq!(out.own.get("slides/slide1.xml"), Some(&Why::Names));
    assert!(same(&out.parts, &now, "tags/tag1.xml"));
}

#[test]
fn a_part_the_reader_had_to_mend_is_not_written_back() {
    let mut broken = file();
    put(&mut broken, "slides/slide1.xml", "<slide><t>One</slide>");
    let out = restored(&broken, &written(), &written());
    assert_eq!(out.own.get("slides/slide1.xml"), Some(&Why::Unreadable));
    let own = BTreeSet::from(["slides/slide2.xml".to_owned()]);
    let out = restore(&file(), &written(), &written(), &Rules { never: &[], own: &own, grammar: |_| None });
    assert_eq!(out.own, BTreeMap::from([("slides/slide2.xml".to_owned(), Why::Own)]));
}

#[test]
fn what_is_wrong_after_a_change_stays_out() {
    // The order of calculation: the kit writes none, and the file's names cells that are gone.
    let mut old = file();
    put(
        &mut old,
        "_rels/deck.xml.rels",
        &rels(&[("rId7", "slide", "slides/slide1.xml"), ("rId8", "slide", "slides/slide2.xml"), ("rId9", "calcChain", "calcChain.xml")]),
    );
    put(&mut old, "calcChain.xml", "<calcChain/>");
    let out = restored(&old, &written(), &written());
    assert!(out.kept.contains("deck.xml") && out.parts.get("calcChain.xml").is_none());
    let left = relationships(&out.parts, "deck.xml").unwrap();
    assert_eq!(left.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), ["rId7", "rId8"]);
    // One the kit writes itself is not the file's, though it wrote it alike before.
    let chained = |body: &str| {
        let mut parts = written();
        let all = [("rId1", "slide", "slides/slide1.xml"), ("rId2", "slide", "slides/slide2.xml"), ("rId3", "calcChain", "calcChain.xml")];
        put(&mut parts, "_rels/deck.xml.rels", &rels(&all));
        put(&mut parts, "calcChain.xml", body);
        put(
            &mut parts,
            CONTENT_TYPES,
            &types(&[("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("calcChain.xml", "chain")]),
        );
        parts
    };
    let (own, mut old) = (chained("<calcChain own=\"1\"/>"), old);
    let table = text(&old, CONTENT_TYPES).replace("</Types>", "<Override PartName=\"/calcChain.xml\" ContentType=\"app/chain+xml\"/></Types>");
    put(&mut old, CONTENT_TYPES, &table);
    let out = restored(&old, &own, &own);
    assert!(same(&out.parts, &own, "calcChain.xml") && sound(&out.parts));
}

#[test]
fn a_part_that_says_what_must_stay_out_is_the_kits() {
    // The first slide names the relationship of its tags.
    let out = restore(&file(), &written(), &written(), &Rules { never: &["tags"], own: &BTreeSet::new(), grammar: |_| None });
    assert_eq!(out.own, BTreeMap::from([("slides/slide1.xml".to_owned(), Why::Dangling)]));
    assert!(out.parts.get("tags/tag1.xml").is_none() && out.kept.contains("slides/slide2.xml"));
}

#[test]
fn a_picture_of_a_kind_the_kit_does_not_know_stays_what_the_file_says() {
    let of_type = |mut parts: Parts, content_type: &str| {
        let table = text(&parts, CONTENT_TYPES).replace("image/png", content_type);
        put(&mut parts, CONTENT_TYPES, &table);
        parts
    };
    let (old, base) = (of_type(file(), "application/pdf"), of_type(written(), "application/octet-stream"));
    let mut now = base.clone();
    put(&mut now, "slides/slide2.xml", "<slide><t>Second</t></slide>");
    let out = restored(&old, &base, &now);
    assert_eq!(out.own, BTreeMap::from([("slides/slide2.xml".to_owned(), Why::Changed)]));
    assert!(same(&out.parts, &old, CONTENT_TYPES));
    // One the kit gave another kind has that.
    let out = restored(&old, &base, &of_type(written(), "image/png"));
    assert_eq!(out.own.get("media/image5.png"), Some(&Why::ContentType));
}

#[test]
fn a_file_of_another_kind_keeps_the_type_the_kit_writes() {
    let mut now = written();
    put(&mut now, CONTENT_TYPES, &types(&[("deck.xml", "template"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide")]));
    let out = restored(&file(), &written(), &now);
    assert_eq!(out.own, BTreeMap::from([("deck.xml".to_owned(), Why::ContentType)]));
    assert!(Types::read(&out.parts).unwrap().is("deck.xml", "app/template+xml"));
}

#[test]
fn a_file_that_names_a_part_it_does_not_have_gives_way() {
    let mut old = file();
    old.take("tags/tag1.xml");
    let out = restored(&old, &written(), &written());
    assert_eq!(out.own.get("slides/slide1.xml"), Some(&Why::Dangling));
    assert!(sound(&out.parts));
}

#[test]
fn names_are_found_without_regard_to_case_and_escapes() {
    let mut old = file();
    let picture = old.take("media/image5.png").unwrap();
    old.put("Media/My Image.png", picture.clone());
    put(&mut old, "slides/_rels/slide1.xml.rels", &rels(&[("rId2", "image", "../media/My%20Image.png"), ("rId3", "tags", "/Tags/tag1.xml#top")]));
    let mut base = written();
    base.take("media/image5.png");
    base.put("media/my image.png", picture);
    put(&mut base, "slides/_rels/slide1.xml.rels", &rels(&[("rId1", "image", "../media/my image.png")]));
    let out = restored(&old, &base, &base);
    assert!(out.own.is_empty(), "{:?}", out.own);
    assert_eq!(out.parts.spelled("media/my image.png"), Some("Media/My Image.png"));
}

#[test]
fn a_package_is_unpacked_within_limits_and_packed_again() {
    let bytes = file().pack().unwrap();
    assert_eq!(Parts::unpack(&bytes, LIMITS).unwrap(), file());
    assert!(Parts::unpack(&bytes, Limits { total: 100, ..LIMITS }).is_err());
    assert!(Parts::unpack(&bytes, Limits { parts: 3, ..LIMITS }).is_err());
    assert!(Parts::unpack(b"not a package", LIMITS).is_err());
    let mut parts = file();
    parts.take("deck.xml");
    assert!(parts.get("deck.xml").is_none() && same(&parts, &file(), "tags/tag1.xml") && same(&parts, &file(), "_rels/.rels"));
}

#[test]
fn well_formed_parts_are_told_from_broken_ones() {
    for good in [
        "<a/>",
        "\u{feff}<?xml version=\"1.0\"?>\n<a b='>' c=\"/\"><!-- <x> --><b/>x &gt; y&#160;&#xA0;<![CDATA[<b> & ]]></a >\n",
        "<a b = '1'\n c='&quot;' />",
        "<w:p><w:r/></w:p>",
        "<_a.b-1 é='1' x:_c='2'>] ]> ]]&gt;</_a.b-1>",
    ] {
        assert!(well_formed(good), "{good}");
    }
    for bad in [
        "",
        "text",
        "<a>",
        "<a></b>",
        "<a><b></a></b>",
        "<a/><b/>",
        "<a/>x",
        "<a b=\"></a>",
        "<!DOCTYPE a><a/>",
        "<a><!-- </a>",
        "< a/>",
        "<a b=1/>",
        "<a b/>",
        "<a b='1' b='2'/>",
        "<a b='1'c='2'/>",
        "<a b='<'/>",
        "<a>&nbsp;</a>",
        "<a/><![CDATA[x]]>",
        "<a b='x & y'/>",
        "<a>\u{1}</a>",
        "<a b='&#0;'/>",
        "<a>&#x1F;</a>",
        "<a>]]></a>",
        "<1a/>",
        "<a:/>",
        "<a:b:c/>",
        "<a .b='1'/>",
        "<a b='1' c='2' b='3'/>",
    ] {
        assert!(!well_formed(bad), "{bad}");
    }
}

/// `written`, without its second slide.
fn without_the_second() -> Parts {
    let mut now = written();
    now.take("slides/slide2.xml");
    now.take("slides/_rels/slide2.xml.rels");
    put(&mut now, "deck.xml", "<deck><s id=\"rId1\"/></deck>");
    put(&mut now, "_rels/deck.xml.rels", &rels(&[("rId1", "slide", "slides/slide1.xml")]));
    put(&mut now, CONTENT_TYPES, &types(&[("deck.xml", "deck"), ("slides/slide1.xml", "slide")]));
    now
}

#[test]
fn a_slide_taken_out_does_not_come_back_through_a_jump_the_kit_does_not_know() {
    // From the slide itself, and from the part only the file knows.
    let mut jump = file();
    put(&mut jump, "slides/_rels/slide1.xml.rels", &rels(&[("rId2", "image", "../media/image5.png"), ("rId3", "slide", "slide2.xml")]));
    let mut far = file();
    put(&mut far, "tags/_rels/tag1.xml.rels", &rels(&[("rId1", "slide", "../slides/slide2.xml")]));
    for old in [jump, far] {
        assert!(restored(&old, &written(), &written()).own.is_empty());
        let out = restored(&old, &written(), &without_the_second());
        assert_eq!(out.own.get("slides/slide1.xml"), Some(&Why::Gone));
        assert!(out.parts.get("slides/slide2.xml").is_none() && out.parts.get("tags/tag1.xml").is_none());
        assert!(out.kept.contains("media/image5.png") && sound(&out.parts));
    }
}

#[test]
fn a_part_the_kit_asks_to_write_itself_does_not_come_with_another() {
    let own = BTreeSet::from(["tags/tag1.xml".to_owned()]);
    let out = restore(&file(), &written(), &written(), &Rules { never: &[], own: &own, grammar: |_| None });
    assert_eq!(out.own, BTreeMap::from([("slides/slide1.xml".to_owned(), Why::Own)]));
    assert!(out.parts.get("tags/tag1.xml").is_none());
}

#[test]
fn another_picture_under_its_old_name_changes_the_slide_that_shows_it() {
    // The file has the picture as a drawing too, which a reader that can shows instead.
    let mut old = file();
    put(
        &mut old,
        "slides/_rels/slide1.xml.rels",
        &rels(&[("rId2", "image", "../media/image5.png"), ("rId3", "tags", "../tags/tag1.xml"), ("rId4", "image", "../media/image6.svg")]),
    );
    put(&mut old, "media/image6.svg", "<svg/>");
    let kinds =
        [("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("tags/tag1.xml", "tag"), ("media/image6.svg", "svg")];
    put(&mut old, CONTENT_TYPES, &types(&kinds));
    assert!(restored(&old, &written(), &written()).kept.contains("media/image6.svg"));
    let mut now = written();
    put(&mut now, "media/image5.png", "ANOTHER");
    let out = restored(&old, &written(), &now);
    assert_eq!(out.own, BTreeMap::from([("media/image5.png".to_owned(), Why::Changed), ("slides/slide1.xml".to_owned(), Why::Relationships)]));
    assert!(out.parts.get("media/image6.svg").is_none() && out.kept.contains("slides/slide2.xml"));
    // The other way round: the kit knows the drawing, and a new one is not shown by the old picture.
    let kinds = [("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("media/image6.svg", "svg")];
    let drawn = |body: &str| {
        let mut parts = written();
        put(&mut parts, "slides/_rels/slide1.xml.rels", &rels(&[("rId1", "image", "../media/image6.svg")]));
        put(&mut parts, "media/image6.svg", body);
        put(&mut parts, CONTENT_TYPES, &types(&kinds).replace("app/svg+xml", "image/svg+xml"));
        parts
    };
    let table = types(&[&kinds[..], &[("tags/tag1.xml", "tag")]].concat()).replace("app/svg+xml", "image/svg+xml");
    put(&mut old, CONTENT_TYPES, &table);
    assert!(restored(&old, &drawn("<svg/>"), &drawn("<svg/>")).own.is_empty());
    let out = restored(&old, &drawn("<svg/>"), &drawn("<svg new='1'/>"));
    assert_eq!(out.own.get("slides/slide1.xml"), Some(&Why::Relationships));
}

const PROPERTY_TYPES: [(&str, &str); 3] = [("docProps/core.xml", "core"), ("docProps/app.xml", "app"), ("docProps/custom.xml", "custom")];

/// `parts` with parts of its own beside the document: id, last words of the type, name, body.
fn beside(mut parts: Parts, kinds: &[(&str, &str)], all: &[(&str, &str, &str, &str)]) -> Parts {
    let mut links = vec![("rId1", "officeDocument", "deck.xml")];
    for &(id, kind, name, body) in all {
        links.push((id, kind, name));
        put(&mut parts, name, body);
    }
    put(&mut parts, "_rels/.rels", &rels(&links));
    let mut slides = vec![("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("tags/tag1.xml", "tag")];
    slides.retain(|(name, _)| parts.get(name).is_some());
    slides.extend(kinds.iter().filter(|(name, _)| parts.get(name).is_some()));
    put(&mut parts, CONTENT_TYPES, &types(&slides));
    parts
}

fn text(parts: &Parts, name: &str) -> String {
    String::from_utf8(parts.get(name).unwrap().to_vec()).unwrap()
}

fn core(inside: &str) -> String {
    format!("<cp:core {CORE}>{inside}</cp:core>")
}

/// What the kit writes with this title.
fn titled(title: &str) -> Parts {
    let core = core(&format!("<dc:title>{title}</dc:title>"));
    beside(
        written(),
        &PROPERTY_TYPES,
        &[("rId2", "core-properties", "docProps/core.xml", core.as_str()), ("rId3", "extended-properties", "docProps/app.xml", "<app/>")],
    )
}

#[test]
fn what_only_the_package_leads_to_stays_and_its_signature_goes() {
    let kinds = [("docProps/core0.xml", "core"), ("docProps/custom.xml", "custom"), ("meta/label.xml", "label"), ("sign/origin.xml", "origin")];
    let theirs = core("<dc:title>Old</dc:title><dc:language>nb-NO</dc:language>");
    let old = beside(
        file(),
        &kinds,
        &[
            ("rId5", "core-properties", "docProps/core0.xml", theirs.as_str()),
            ("rId6", "custom-properties", "docProps/custom.xml", "<custom>kept</custom>"),
            ("rId7", "classificationlabels", "meta/label.xml", "<label/>"),
            ("rId8", "digital-signature/origin", "sign/origin.xml", "<origin/>"),
            ("rId9", "thumbnail", "docProps/small.png", "SMALL"),
        ],
    );
    let mut now = titled("New");
    put(&mut now, "slides/slide2.xml", "<slide><t>Second</t></slide>");
    let out = restore(&old, &titled("Old"), &now, &Rules { never: &["thumbnail"], own: &BTreeSet::new(), grammar: |_| None });
    for name in ["docProps/custom.xml", "meta/label.xml", "slides/slide1.xml", "deck.xml"] {
        assert!(same(&out.parts, &old, name), "{name}");
    }
    // The kit writes the title where the file has it, and no statistics where the file has none.
    assert_eq!(text(&out.parts, "docProps/core0.xml"), core("<dc:title>New</dc:title><dc:language>nb-NO</dc:language>"));
    for name in ["docProps/core.xml", "docProps/app.xml", "sign/origin.xml", "docProps/small.png"] {
        assert!(out.parts.get(name).is_none(), "{name}");
    }
    let ids: Vec<String> = relationships(&out.parts, "").unwrap().into_iter().map(|one| one.id).collect();
    assert_eq!(ids, ["rId1", "rId5", "rId6", "rId7"]);

    // The label leads to the properties: they are still the new ones.
    let mut far = old.clone();
    put(&mut far, "meta/_rels/label.xml.rels", &rels(&[("rId1", "about", "../docProps/core0.xml")]));
    let out = restored(&far, &titled("Old"), &now);
    assert!(out.kept.contains("meta/label.xml") && text(&out.parts, "docProps/core0.xml").contains("New"));

    // The kit asks for its own properties: it left out some that must not come back.
    let own = BTreeSet::from(["docprops/core0.xml".to_owned()]);
    let out = restore(&old, &titled("Old"), &titled("Old"), &Rules { never: &[], own: &own, grammar: |_| None });
    assert_eq!(out.own.get("docProps/core.xml"), Some(&Why::Own));
    assert!(out.parts.get("docProps/core0.xml").is_none() && sound(&out.parts));

    // The file does not say of what type its properties are: the kit's stand.
    let mut unsaid = old.clone();
    let table = text(&unsaid, CONTENT_TYPES).replace("/docProps/core0.xml", "/docProps/other.xml");
    put(&mut unsaid, CONTENT_TYPES, &table);
    let out = restored(&unsaid, &titled("Old"), &now);
    assert_eq!(out.own.get("docProps/core.xml"), Some(&Why::ContentType));
    assert!(text(&out.parts, "docProps/core.xml").contains("New") && sound(&out.parts));
}

#[test]
fn what_the_package_no_longer_leads_to_goes_and_what_only_ends_alike_stays() {
    let links = |parts: Parts, more: &str| {
        let mut parts = parts;
        let links = text(&parts, "_rels/.rels").replace("</Relationships>", &format!("{more}</Relationships>"));
        put(&mut parts, "_rels/.rels", &links);
        parts
    };
    let site =
        |id: &str, to: &str| format!("<Relationship Id=\"{id}\" Type=\"{TYPE}/site\" Target=\"https://example.org/{to}\" TargetMode=\"External\"/>");
    let meta = |id: &str, of: &str, to: &str| format!("<Relationship Id=\"{id}\" Type=\"http://{of}.example/meta\" Target=\"{to}\"/>");
    let with = |mut parts: Parts, name: &str| {
        put(&mut parts, name, "PNG");
        parts
    };
    let old = links(with(with(file(), "a.png"), "b.png"), &(site("rId2", "old") + &meta("rId3", "a", "a.png#one") + &meta("rId4", "b", "b.png")));
    let base = links(with(written(), "a.png"), &(site("rId2", "old") + &meta("rId3", "a", "a.png#one")));
    let now = links(with(written(), "a.png"), &(site("rId2", "new") + &meta("rId3", "a", "a.png#two")));
    let out = restored(&old, &base, &now);
    let left: Vec<String> = relationships(&out.parts, "").unwrap().into_iter().map(|one| one.target + &one.place).collect();
    assert_eq!(left, ["deck.xml", "b.png", "https://example.org/new", "a.pngtwo"]);
}

#[test]
fn a_kit_that_names_the_document_its_own_way_does_not_get_the_files_beside_it() {
    let mut old = file();
    let deck = old.take("deck.xml").unwrap();
    old.put("deck2.xml", deck);
    let links = old.take("_rels/deck.xml.rels").unwrap();
    old.put("_rels/deck2.xml.rels", links);
    put(&mut old, "_rels/.rels", &rels(&[("rId4", "officeDocument", "deck2.xml")]));
    put(
        &mut old,
        CONTENT_TYPES,
        &types(&[("deck2.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("tags/tag1.xml", "tag")]),
    );
    let out = restored(&old, &written(), &written());
    assert_eq!(out.own, BTreeMap::from([("deck.xml".to_owned(), Why::New)]));
    assert!(out.parts.get("deck2.xml").is_none());
    let links = relationships(&out.parts, "").unwrap();
    assert_eq!(links.iter().map(|one| one.target.as_str()).collect::<Vec<_>>(), ["deck.xml"]);
}

#[test]
fn a_file_of_the_strict_form_is_not_mixed_with_the_other() {
    let mut old = file();
    let links = rels(&[("rId1", "officeDocument", "deck.xml")]).replace("schemas.openxmlformats.org", "purl.oclc.org/ooxml");
    put(&mut old, "_rels/.rels", &links);
    let out = restored(&old, &written(), &written());
    assert!(out.kept.is_empty() && out.own.values().all(|why| *why == Why::Strict));
    assert_eq!(out.parts, written());
}

#[test]
fn a_broken_table_of_types_is_not_written_back() {
    let mut old = file();
    let table = text(&old, CONTENT_TYPES);
    put(&mut old, CONTENT_TYPES, &(table + "<x/>"));
    let out = restored(&old, &written(), &written());
    assert_eq!(out.parts, written());
    assert_eq!(out.own.get("deck.xml"), Some(&Why::Unreadable));
    // One that says twice what a part is, or what an extension is.
    for more in
        ["<Override PartName=\"/Slides/slide1.xml\" ContentType=\"app/other+xml\"/>", "<Default Extension=\"PNG\" ContentType=\"image/png\"/>"]
    {
        let mut old = file();
        let table = text(&old, CONTENT_TYPES).replace("</Types>", &format!("{more}</Types>"));
        put(&mut old, CONTENT_TYPES, &table);
        assert_eq!(restored(&old, &written(), &written()).parts, written(), "{more}");
    }
}

#[test]
fn no_part_has_the_name_of_a_folder() {
    // Neither the file nor the kit has two such; the file with the kit's properties would.
    let old = beside(file(), &[("docProps", "notes")], &[("rId5", "notes", "docProps", "<notes/>")]);
    assert!(sound(&old) && sound(&titled("New")));
    assert_eq!(with_properties(&old, &written(), &titled("New")), None);
    let mut now = titled("New");
    put(&mut now, "slides/slide2.xml", "<slide><t>Second</t></slide>");
    assert_eq!(restored(&old, &written(), &now).parts, now);
}

#[test]
fn a_part_the_document_holds_already_is_not_held_twice() {
    let film: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
    let mut old = file();
    old.put("media/film.mp4", film.clone());
    let bytes = old.pack().unwrap();
    let limits = Limits { total: 1 << 20, parts: 100 };
    let mut known = Parts::default();
    known.put("media/film.mp4", film.clone());
    known.put("deck.xml", b"<deck/>".to_vec());
    known.put("tags/tag1.xml", [old.get("tags/tag1.xml").unwrap().as_slice(), b"more"].concat());
    let out = Parts::unpack_like(&bytes, limits, &known).unwrap();
    assert_eq!(out, old);
    assert!(Arc::ptr_eq(out.get("media/film.mp4").unwrap(), known.get("media/film.mp4").unwrap()));
    // One that differs far in, and one that is longer.
    for other in [[&film[..150_000], b"!", &film[150_001..]].concat(), [film.as_slice(), b"!"].concat()] {
        known.put("media/film.mp4", other);
        assert_eq!(Parts::unpack_like(&bytes, limits, &known).unwrap(), old);
    }
    assert!(Parts::unpack_like(&bytes, Limits { total: 200_100, ..limits }, &known).is_err());
}

#[test]
fn an_archive_with_two_parts_of_one_name_is_refused() {
    let bytes = package(&[("deck.xml", "new".into()), ("beck.xml", "old".into())]).pack().unwrap();
    assert!(Parts::unpack(&bytes, LIMITS).is_ok());
    for name in [b"deck.xml", b"DECK.xml"] {
        let mut twice = bytes.clone();
        while let Some(at) = twice.windows(8).position(|word| word == b"beck.xml") {
            twice[at..at + 8].copy_from_slice(name);
        }
        assert!(Parts::unpack(&twice, LIMITS).is_err());
    }
}

const CORE: &str = r#"xmlns:cp="cp" xmlns:dc="dc""#;

#[test]
fn a_new_title_leaves_the_properties_the_kit_does_not_know() {
    let old = format!("<cp:core {CORE}><dc:title>Old</dc:title><dc:language>nb-NO</dc:language><cp:version>3</cp:version></cp:core>");
    let base = format!("<cp:core {CORE}><dc:title>Old</dc:title></cp:core>");
    let now = format!(
        "<cp:core {CORE} xmlns:t=\"t\" xmlns:x=\"x\"><dc:title>New &amp; good</dc:title><t:modified x:type=\"t:W3CDTF\">2026</t:modified></cp:core>"
    );
    let out = String::from_utf8(patch(old.as_bytes(), Some(base.as_bytes()), Some(now.as_bytes())).unwrap()).unwrap();
    assert_eq!(
        out,
        format!(
            "<cp:core {CORE} xmlns:t=\"t\" xmlns:x=\"x\"><dc:title>New &amp; good</dc:title><dc:language>nb-NO</dc:language><cp:version>3</cp:version><t:modified x:type=\"t:W3CDTF\">2026</t:modified></cp:core>"
        )
    );
    // Taken away again: gone from the file too. Nothing new: the bytes as they were.
    let empty = format!("<cp:core {CORE}/>");
    let out = String::from_utf8(patch(old.as_bytes(), Some(base.as_bytes()), Some(empty.as_bytes())).unwrap()).unwrap();
    assert!(!out.contains("dc:title") && out.contains("nb-NO"));
    let spaced = old.replace("><", ">\r\n<");
    assert_eq!(patch(spaced.as_bytes(), Some(base.as_bytes()), Some(base.as_bytes())).unwrap(), spaced.as_bytes());
    // What stands before the root stays, to the end of its line.
    let head = "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<!-- by <cp:core> -->\n";
    let (old, base, now) = (format!("{head}{old}"), base.as_bytes(), base.replace("Old", "New"));
    let out = String::from_utf8(patch(old.as_bytes(), Some(base), Some(now.as_bytes())).unwrap()).unwrap();
    assert_eq!(out, old.replace("Old", "New"));
}

#[test]
fn a_custom_property_keeps_its_number_and_a_new_one_takes_a_free_one() {
    let one = |pid: u32, name: &str, value: &str| format!("<property pid=\"{pid}\" name=\"{name}\"><v>{value}</v></property>");
    let all = |inside: String| format!("<Properties xmlns=\"c\">{inside}</Properties>").into_bytes();
    let old = all(one(7, "Client", "Ann") + &one(9, "Kept", "yes"));
    let base = all(one(2, "Client", "Ann"));
    let now = all(one(2, "Client", "Bo") + &one(3, "Case", "12"));
    assert_eq!(patch(&old, Some(&base), Some(&now)).unwrap(), all(one(7, "Client", "Bo") + &one(9, "Kept", "yes") + &one(10, "Case", "12")));
    // No number is larger than the standard has them.
    let old = all(one(2, "Client", "Ann") + &one(2_147_483_647, "Kept", "yes"));
    let kept = one(2, "Client", "Bo") + &one(2_147_483_647, "Kept", "yes");
    assert_eq!(patch(&old, Some(&base), Some(&now)).unwrap(), all(kept + &one(3, "Case", "12")));
    // One taken away and one that comes: each other stays where it is.
    let old = all(one(7, "Client", "Ann") + &one(9, "Kept", "yes"));
    let out = patch(&old, Some(&base), Some(&all(one(2, "Case", "12")))).unwrap();
    assert_eq!(out, all(one(9, "Kept", "yes") + &one(10, "Case", "12")));
}

#[test]
fn properties_that_cannot_be_told_apart_are_left_to_the_kit() {
    let base = "<p xmlns:a=\"one\"><a:t>1</a:t></p>";
    let now = "<p xmlns:a=\"one\"><a:t>2</a:t></p>";
    for old in [
        // The prefix means another namespace, the name is there twice, the part is broken.
        "<p xmlns:a=\"two\"><a:t>1</a:t></p>",
        "<p xmlns:b=\"two\"><b:t>1</b:t></p>",
        "<p xmlns:a=\"one\"><a:t>1</a:t><a:t>1</a:t></p>",
        "<p xmlns:a=\"one\"><a:t>1</a:t></p></q>",
        "<other/>",
    ] {
        assert_eq!(patch(old.as_bytes(), Some(base.as_bytes()), Some(now.as_bytes())), None, "{old}");
    }
}

#[test]
fn a_property_of_another_namespace_is_another_property() {
    let old = format!("<cp:core {CORE} xmlns:x=\"x\"><x:title>Theirs</x:title></cp:core>");
    let now = "<core xmlns=\"cp\" xmlns:d=\"dc\"><d:title>Ours</d:title></core>";
    let out = String::from_utf8(patch(old.as_bytes(), None, Some(now.as_bytes())).unwrap()).unwrap();
    assert_eq!(out, format!("<cp:core {CORE} xmlns:x=\"x\" xmlns:d=\"dc\"><x:title>Theirs</x:title><d:title>Ours</d:title></cp:core>"));
    // Under two prefixes, but of one namespace: the same one.
    let (old, again) = (core("<dc:title>Ours</dc:title><cp:version>3</cp:version>"), now.replace("Ours", "Newer"));
    let out = String::from_utf8(patch(old.as_bytes(), Some(now.as_bytes()), Some(again.as_bytes())).unwrap()).unwrap();
    assert_eq!(out, format!("<cp:core {CORE} xmlns:d=\"dc\"><d:title>Newer</d:title><cp:version>3</cp:version></cp:core>"));
}

#[test]
fn new_properties_alone_change_nothing_but_their_part() {
    let theirs = core("<dc:title>Old</dc:title><cp:version>3</cp:version>");
    let old = beside(file(), &PROPERTY_TYPES, &[("rId2", "core-properties", "docProps/core.xml", theirs.as_str())]);
    let out = with_properties(&old, &titled("Old"), &titled("New")).unwrap();
    for name in old.names().filter(|name| *name != "docProps/core.xml") {
        assert!(same(&out, &old, name), "{name}");
    }
    assert_eq!(out.names().count(), old.names().count());
    assert_eq!(text(&out, "docProps/core.xml"), core("<dc:title>New</dc:title><cp:version>3</cp:version>"));
    assert_eq!(with_properties(&old, &titled("Old"), &titled("Old")).unwrap(), old);
    // A signed file, and one of the strict form, whose properties have other names.
    let signed = beside(file(), &[("sign/origin.xml", "origin")], &[("rId8", "digital-signature/origin", "sign/origin.xml", "<origin/>")]);
    assert_eq!(with_properties(&signed, &titled("Old"), &titled("New")), None);
    let mut other = old.clone();
    put(&mut other, "_rels/.rels", &text(&old, "_rels/.rels").replace("schemas.openxmlformats.org", "purl.oclc.org/ooxml"));
    assert_eq!(with_properties(&other, &titled("Old"), &titled("New")), None);
}

#[test]
fn a_title_goes_where_a_reader_looks_for_it() {
    let theirs = core("<dc:title>Old</dc:title><cp:version>3</cp:version>");
    let all = [("rId5", "core-properties", "meta/core.xml", theirs.as_str()), ("rId6", "core-properties", "docProps/core.xml", theirs.as_str())];
    let kinds = [("meta/core.xml", "core"), ("docProps/core.xml", "core")];
    let old = beside(file(), &kinds, &all);
    let mut now = titled("New");
    put(&mut now, "slides/slide2.xml", "<slide><t>Second</t></slide>");
    // Two of the one kind there is one of.
    assert_eq!(with_properties(&old, &titled("Old"), &titled("New")), None);
    assert_eq!(restored(&old, &titled("Old"), &now).parts, now);
    // The first is another maker's, whose type ends in the same word.
    let mut old = old;
    let links = text(&old, "_rels/.rels").replacen(&format!("{TYPE}/core-properties"), "https://example.org/core-properties", 1);
    put(&mut old, "_rels/.rels", &links);
    for out in [with_properties(&old, &titled("Old"), &titled("New")).unwrap(), restored(&old, &titled("Old"), &now).parts] {
        assert!(same(&out, &old, "meta/core.xml"));
        assert_eq!(text(&out, "docProps/core.xml"), core("<dc:title>New</dc:title><cp:version>3</cp:version>"));
    }
    // The file says it is XML and no more: a reader does not take it for the properties.
    let old = beside(file(), &[("docProps/core.xml", "any")], &all[1..]);
    assert_eq!(with_properties(&old, &titled("Old"), &titled("New")), None);
    let out = restored(&old, &titled("Old"), &now);
    assert_eq!(out.own.get("docProps/core.xml"), Some(&Why::ContentType));
    assert!(same(&out.parts, &now, "docProps/core.xml") && Types::read(&out.parts).unwrap().is("docProps/core.xml", "app/core+xml"));
}

#[test]
fn the_first_custom_property_brings_its_part_a_relationship_and_a_type() {
    let custom = "<Properties xmlns=\"c\"><property pid=\"2\" name=\"Client\"><v>Ann</v></property></Properties>";
    let with = |parts: Parts| {
        let core = core("<dc:title>Old</dc:title>");
        let all = [("rId2", "core-properties", "docProps/core.xml", core.as_str()), ("rId4", "custom-properties", "docProps/custom.xml", custom)];
        beside(parts, &PROPERTY_TYPES, &all)
    };
    let old = beside(file(), &PROPERTY_TYPES, &[("rId2", "thumbnail", "docProps/small.png", "SMALL")]);
    let now = with(written());
    let mut base = now.clone();
    base.take("docProps/custom.xml");
    let out = with_properties(&old, &base, &now).unwrap();
    assert!(same(&out, &now, "docProps/custom.xml") && same(&out, &old, "slides/slide1.xml") && sound(&out));
    let links = relationships(&out, "").unwrap();
    // `rId2` is another part's in the file.
    assert_eq!(links.last().map(|one| (one.id.as_str(), one.target.as_str())), Some(("rId3", "docprops/custom.xml")));
    assert!(Types::read(&out).unwrap().is("docProps/custom.xml", "app/custom+xml"));
    // Taken away again: the part stays and says nothing.
    let out = with_properties(&out, &now, &base).unwrap();
    assert_eq!(text(&out, "docProps/custom.xml"), "<Properties xmlns=\"c\"/>");
    // The name is another part's already.
    let mut taken = old.clone();
    put(&mut taken, "docProps/custom.xml", "<other/>");
    assert_eq!(with_properties(&taken, &base, &now), None);
}

#[test]
fn what_was_written_says_how_much_of_the_file_still_stands() {
    let mut writes = Writes::default();
    assert!(writes.none() && !writes.only_properties());
    writes.properties = true;
    assert!(writes.only_properties());
    for other in [Writes { content: true, ..writes }, Writes { calculated: true, ..writes }, Writes { password: true, ..writes }] {
        assert!(!other.only_properties() && !other.none());
    }
    let nothing = Writes::default();
    for alone in [Writes { content: true, ..nothing }, Writes { calculated: true, ..nothing }, Writes { password: true, ..nothing }] {
        assert!(!alone.only_properties() && !alone.none());
    }
}

#[test]
fn a_save_writes_the_file_its_properties_or_the_parts_that_changed() {
    let old = beside(file(), &[], &[("rId9", "thumbnail", "docProps/small.png", "SMALL")]);
    let (rules, none) = (["thumbnail"], BTreeSet::new());
    let rules = Rules { never: &rules, own: &none, grammar: |_| None };
    let source = Source::read("deck", old.pack().unwrap(), ());
    let opened = source.file().unwrap();
    let parts = |saved: Saved| match saved {
        Saved::Same => None,
        Saved::Parts(parts) => Some(parts),
    };
    assert!(parts(save(opened, "deck", &titled("Old"), &titled("Old"), LIMITS, &rules)).is_none());
    // The title alone: the rest is the file's, its small picture too.
    let out = parts(save(opened, "deck", &titled("Old"), &titled("New"), LIMITS, &rules)).unwrap();
    assert!(same(&out, &old, "docProps/small.png") && text(&out, "docProps/core.xml").contains("New"));
    // The document: the small picture shows the old one.
    let mut now = titled("New");
    put(&mut now, "slides/slide2.xml", "<slide><t>Second</t></slide>");
    let out = parts(save(opened, "deck", &titled("Old"), &now, LIMITS, &rules)).unwrap();
    assert!(same(&out, &old, "slides/slide1.xml") && same(&out, &now, "slides/slide2.xml"));
    assert!(out.get("docProps/small.png").is_none());
    // Another format, though nothing changed: not the file's bytes.
    assert!(parts(save(opened, "other", &titled("Old"), &titled("Old"), LIMITS, &rules)).is_some());
    // The kit writes a slide alike and asks for its own: the file has more than it read.
    let own = BTreeSet::from(["slides/slide2.xml".to_owned()]);
    let rules = Rules { own: &own, ..rules };
    for now in [titled("Old"), titled("New")] {
        let out = parts(save(opened, "deck", &titled("Old"), &now, LIMITS, &rules)).unwrap();
        assert!(same(&out, &now, "slides/slide2.xml") && same(&out, &old, "slides/slide1.xml"));
    }
}

#[test]
fn what_changed_beside_the_properties_is_not_passed_over() {
    let site = |to: &str| {
        let mut parts = titled("Old");
        let more =
            format!("<Relationship Id=\"rId8\" Type=\"{TYPE}/site\" Target=\"https://example.org/{to}\" TargetMode=\"External\"/></Relationships>");
        let links = text(&parts, "_rels/.rels").replace("</Relationships>", &more);
        put(&mut parts, "_rels/.rels", &links);
        parts
    };
    let kind = |of: &str| {
        let mut parts = titled("Old");
        let table = text(&parts, CONTENT_TYPES).replace("app/deck+xml", of);
        put(&mut parts, CONTENT_TYPES, &table);
        parts
    };
    assert!(only_properties(&titled("Old"), &titled("New")) && only_properties(&site("a"), &site("a")));
    assert!(!only_properties(&site("a"), &site("b")) && !only_properties(&site("a"), &titled("Old")));
    assert!(!only_properties(&kind("app/deck+xml"), &kind("app/template+xml")));
}

#[test]
fn the_file_is_the_new_one_once_the_bytes_reached_it() {
    let (properties, content) = (Writes { properties: true, ..Writes::default() }, Writes { content: true, ..Writes::default() });
    let mut source = Source::read(".DOCX", b"one".to_vec(), 1);
    let of = |source: &Source<u8>| source.file().map(|file| (file.format.clone(), file.bytes.to_vec(), file.known));
    source.wrote(properties);
    source.wrote(content);
    assert_eq!(source.since(), properties.and(content));
    // A copy, or a write that failed: the file is as it was.
    source.give("docx", b"two".to_vec(), 2);
    assert_eq!(of(&source), Some(("docx".to_owned(), b"one".to_vec(), 1)));
    assert_eq!(source.since(), properties.and(content));
    // What was written while the host wrote the file is still to be saved.
    source.wrote(properties);
    source.saved();
    assert_eq!(of(&source), Some(("docx".to_owned(), b"two".to_vec(), 2)));
    assert_eq!(source.since(), properties);
    // Said twice, or with no save before it, it says nothing new.
    source.saved();
    assert_eq!(source.since(), properties);
    source.forget();
    assert!(source.file().is_none() && source.since().none());
}

/// What the slides of [`file`] are made of.
fn of_slides(content_type: &str) -> Option<&'static Grammar> {
    static SLIDE: std::sync::LazyLock<Grammar> =
        std::sync::LazyLock::new(|| Grammar::new().lists("slide").props("deck").text("t").last("tags").keys("s", "id"));
    (content_type == "app/slide+xml").then(|| &*SLIDE)
}

fn merging(original: &Parts, base: &Parts, now: &Parts) -> Restored {
    restore(original, base, now, &Rules { never: &["calcChain"], own: &BTreeSet::new(), grammar: of_slides })
}

#[test]
fn a_changed_slide_keeps_what_nobody_changed_in_it() {
    let mut now = written();
    put(&mut now, "slides/slide1.xml", "<slide><t>One more</t></slide>");
    let out = merging(&file(), &written(), &now);
    assert_eq!(text(&out.parts, "slides/slide1.xml"), "<slide dirty=\"0\"><t>One more</t><tags id=\"rId3\"/></slide>");
    assert_eq!((out.merged.len(), out.own.len()), (1, 0), "{:?}", out.own);
    // Its relationships are the file's, with the tag part the kit does not know.
    for name in ["slides/_rels/slide1.xml.rels", "tags/tag1.xml", "slides/slide2.xml", CONTENT_TYPES] {
        assert!(same(&out.parts, &file(), name), "{name}");
    }
}

#[test]
fn a_changed_slide_gets_the_relationships_of_what_is_new_and_loses_those_of_what_went() {
    let mut now = written();
    put(&mut now, "slides/slide1.xml", "<slide xmlns:r=\"R\"><t>One</t><pic r:id=\"rId1\"/><pic r:id=\"rId2\"/></slide>");
    put(&mut now, "slides/_rels/slide1.xml.rels", &rels(&[("rId1", "image", "../media/image5.png"), ("rId2", "image", "../media/image6.png")]));
    put(&mut now, "media/image6.png", "NEW");
    let out = merging(&file(), &written(), &now);
    let slide = text(&out.parts, "slides/slide1.xml");
    assert_eq!(slide, "<slide dirty=\"0\" xmlns:r=\"R\"><t lang=\"en\">One</t><pic r:id=\"rId2\"/><pic r:id=\"rId1\"/><tags id=\"rId3\"/></slide>");
    let all = relationships(&out.parts, "slides/slide1.xml").unwrap();
    let to = |id: &str| all.iter().find(|one| one.id == id).map(|one| one.target.as_str());
    assert_eq!((to("rId2"), to("rId1"), to("rId3")), (Some("media/image5.png"), Some("media/image6.png"), Some("tags/tag1.xml")));

    // Taken out again, over the file that has it.
    let saved = out.parts;
    let again = merging(&saved, &now, &written());
    assert!(!text(&again.parts, "slides/slide1.xml").contains("pic"), "{}", text(&again.parts, "slides/slide1.xml"));
    assert!(again.parts.get("media/image6.png").is_none());
}

#[test]
fn a_new_address_of_a_link_leaves_the_slide_the_files() {
    let linked = |mut parts: Parts, link: &str, slide: &str, to: &str| {
        put(&mut parts, "slides/slide2.xml", slide);
        put(&mut parts, "slides/_rels/slide2.xml.rels", &rels(&[(link, "hyperlink", to)]));
        parts
    };
    let old = linked(file(), "rId4", "<slide xmlns:r=\"R\" dirty=\"0\"><t lang=\"en\">Two</t><a r:id=\"rId4\"/></slide>", "https://example.org/old");
    let base = linked(written(), "rId1", "<slide xmlns:r=\"R\"><t>Two</t><a r:id=\"rId1\"/></slide>", "https://example.org/old");
    let now = linked(written(), "rId1", "<slide xmlns:r=\"R\"><t>Two</t><a r:id=\"rId1\"/></slide>", "https://example.org/new");
    let out = merging(&old, &base, &now);
    assert_eq!(text(&out.parts, "slides/slide2.xml"), "<slide xmlns:r=\"R\" dirty=\"0\"><t lang=\"en\">Two</t><a r:id=\"rId1\"/></slide>");
    let all = relationships(&out.parts, "slides/slide2.xml").unwrap();
    assert_eq!(all.iter().map(|one| (one.id.as_str(), one.target.as_str())).collect::<Vec<_>>(), [("rId1", "https://example.org/new")]);
}

#[test]
fn a_slide_that_leads_nowhere_any_more_has_no_relationships() {
    let links = rels(&[("rId4", "hyperlink", "https://example.org/")]);
    let linked = |mut parts: Parts, slide: &str| {
        put(&mut parts, "slides/slide2.xml", slide);
        put(&mut parts, "slides/_rels/slide2.xml.rels", &links);
        parts
    };
    let old = linked(file(), "<slide xmlns:r=\"R\" dirty=\"0\"><t lang=\"en\">Two</t><a r:id=\"rId4\"/></slide>");
    let base = linked(written(), "<slide xmlns:r=\"R\"><t>Two</t><a r:id=\"rId4\"/></slide>");
    let mut now = written();
    put(&mut now, "slides/slide2.xml", "<slide xmlns:r=\"R\"><t>Two</t></slide>");
    now.take("slides/_rels/slide2.xml.rels");
    let out = merging(&old, &base, &now);
    assert_eq!(text(&out.parts, "slides/slide2.xml"), "<slide xmlns:r=\"R\" dirty=\"0\"><t lang=\"en\">Two</t></slide>");
    assert!(out.parts.get("slides/_rels/slide2.xml.rels").is_none());
}

#[test]
fn another_picture_under_its_old_name_is_the_kits_picture() {
    let shown = |mut parts: Parts, slide: &str| {
        put(&mut parts, "slides/slide1.xml", slide);
        parts
    };
    let old = shown(file(), "<slide xmlns:r=\"R\" dirty=\"0\"><t lang=\"en\">One</t><pic r:id=\"rId2\" also=\"rId3\"/></slide>");
    let base = shown(written(), "<slide xmlns:r=\"R\"><t>One</t><pic r:id=\"rId1\"/></slide>");
    let mut now = base.clone();
    put(&mut now, "media/image5.png", "OTHER");
    let out = merging(&old, &base, &now);
    // The element is written anew: what the file had beside the picture shows the old one.
    let slide = text(&out.parts, "slides/slide1.xml");
    assert!(slide.contains("lang=\"en\"") && !slide.contains("also"), "{slide}");
    assert!(same(&out.parts, &now, "media/image5.png"));
}

#[test]
fn a_name_like_an_id_names_no_relationship() {
    let kinds = [("deck.xml", "deck"), ("slides/slide1.xml", "slide"), ("slides/slide2.xml", "slide"), ("notes/n1.xml", "notes")];
    let noted = |mut parts: Parts, slide: &str, notes: &str| {
        put(&mut parts, "slides/slide1.xml", slide);
        put(&mut parts, "slides/_rels/slide1.xml.rels", &rels(&[("rId3", "notes", "../notes/n1.xml")]));
        put(&mut parts, "notes/n1.xml", notes);
        put(&mut parts, CONTENT_TYPES, &types(&kinds));
        parts
    };
    let old = noted(file(), "<slide name=\"rId3\" dirty=\"0\"><t>One</t></slide>", "<x:notes xmlns:x=\"N\">Look</x:notes>");
    let base = noted(written(), "<slide name=\"rId3\"><t>One</t></slide>", "<notes>Look</notes>");
    let now = noted(written(), "<slide name=\"New\"><t>One</t></slide>", "<notes>Seen</notes>");
    let out = merging(&old, &base, &now);
    assert_eq!(text(&out.parts, "slides/slide1.xml"), "<slide name=\"New\" dirty=\"0\"><t>One</t></slide>");
    assert!(same(&out.parts, &now, "notes/n1.xml"));
}

#[test]
fn a_slide_that_names_what_must_not_come_back_is_the_kits() {
    let mut old = file();
    put(&mut old, "slides/slide1.xml", "<slide xmlns:r=\"R\" dirty=\"0\"><t>One</t><tags r:id=\"rId3\"/></slide>");
    let mut now = written();
    put(&mut now, "slides/slide1.xml", "<slide><t>One more</t></slide>");
    let out = restore(&old, &written(), &now, &Rules { never: &["tags"], own: &BTreeSet::new(), grammar: of_slides });
    assert!(same(&out.parts, &now, "slides/slide1.xml") && out.parts.get("tags/tag1.xml").is_none());
}

/// A part under another name is led to by it, from its old folder or a new one, and is what it was.
/// `parts` with a diagram on each of `slides`: the slide, its words, the ids there of the data and
/// of the drawing, and what the data calls the drawing.
fn with_diagram(mut parts: Parts, slides: &[(&str, &str, &str, &str)], said: &str, more: &str) -> Parts {
    let mut kinds = vec![("deck.xml", "deck"), ("tags/tag1.xml", "tag"), ("diagrams/data1.xml", "data"), ("diagrams/drawing1.xml", "drawing")];
    kinds.retain(|(name, _)| parts.get(name).is_some() || name.starts_with("diagrams"));
    for name in ["slides/slide1.xml", "slides/slide2.xml", "slides/slide3.xml"] {
        if parts.get(name).is_some() || slides.iter().any(|(slide, ..)| *slide == name) {
            kinds.push((name, "slide"));
        }
    }
    put(&mut parts, CONTENT_TYPES, &types(&kinds));
    for (slide, words, data, drawing) in slides {
        put(&mut parts, slide, &format!("<slide xmlns:r=\"R\"{more}><t>{words}</t><dgm r:dm=\"{data}\"/></slide>"));
        let leads = [(*data, "diagramData", "../diagrams/data1.xml"), (*drawing, "diagramDrawing", "../diagrams/drawing1.xml")];
        put(&mut parts, &relationships_of(slide), &rels(&leads));
    }
    put(
        &mut parts,
        "diagrams/data1.xml",
        &format!(
            "<d:dataModel{more}><d:extLst><a:ext uri=\"urn:other\"><v:dataModelExt relId=\"other7\"/></a:ext>\
             <a:ext uri=\"{DIAGRAM}\"><x:dataModelExt relId=\"{said}\"/></a:ext></d:extLst></d:dataModel>"
        ),
    );
    put(&mut parts, "diagrams/drawing1.xml", "<drawing/>");
    parts
}

/// The data of the diagram on `slide`, and whether it names the drawing.
fn diagram_of(parts: &Parts, slide: &str) -> (String, bool) {
    let all = relationships(parts, slide).unwrap();
    let data = all.iter().find(|one| one.kind == "diagramData").unwrap().target.clone();
    let text = text(parts, &data);
    let named = all.iter().any(|one| one.target == "diagrams/drawing1.xml" && text.contains(&format!("relId=\"{}\"", one.id)));
    (data, named)
}

#[test]
fn the_data_of_a_diagram_names_its_drawing_as_the_slide_around_it_does() {
    let first = "slides/slide1.xml";
    let old = with_diagram(file(), &[(first, "One", "rId2", "rId6")], "rId6", " dirty=\"0\"");
    let ours = |words| with_diagram(written(), &[(first, words, "rId1", "drawing1")], "drawing1", "");
    // The slide with what changed in it has the file's relationships; the kit's own has not.
    let merged = merging(&old, &ours("One"), &ours("Two"));
    assert!(merged.merged.contains(first) && same(&merged.parts, &old, "diagrams/data1.xml"));
    assert_eq!(diagram_of(&merged.parts, first), ("diagrams/data1.xml".to_owned(), true));
    let whole = restored(&old, &ours("One"), &ours("Two"));
    assert!(whole.own.contains_key(first));
    assert_eq!(diagram_of(&whole.parts, first), ("diagrams/data1.xml".to_owned(), true));
    // The data is the file's but for that word.
    assert_eq!(text(&whole.parts, "diagrams/data1.xml"), text(&old, "diagrams/data1.xml").replace("rId6", "drawing1"));
    assert_eq!(whole.own.get("diagrams/data1.xml"), Some(&Why::Relationships));
}

#[test]
fn a_file_with_a_diagram_that_does_not_go_with_the_kits_parts_is_left_to_the_kit() {
    // The file has a part of the name of a folder the kit has a part in now.
    let slides = [("slides/slide1.xml", "One", "rId2", "rId6")];
    let mut old = with_diagram(file(), &slides, "rId6", "");
    put(&mut old, "docProps", "<notes/>");
    put(&mut old, "_rels/.rels", &rels(&[("rId1", "officeDocument", "deck.xml"), ("rId2", "notes", "docProps")]));
    let typed = |parts: &Parts, more: &str| text(parts, CONTENT_TYPES).replace("</Types>", &format!("{more}</Types>"));
    let types = typed(&old, "<Override PartName=\"/docProps\" ContentType=\"app/notes+xml\"/>");
    put(&mut old, CONTENT_TYPES, &types);
    let ours = |words| with_diagram(written(), &[("slides/slide1.xml", words, "rId1", "drawing1")], "drawing1", "");
    let mut now = ours("Two");
    put(&mut now, "docProps/core.xml", &core("<dc:title>New</dc:title>"));
    put(&mut now, "_rels/.rels", &rels(&[("rId1", "officeDocument", "deck.xml"), ("rId2", "core-properties", "docProps/core.xml")]));
    let types = typed(&now, "<Override PartName=\"/docProps/core.xml\" ContentType=\"app/core+xml\"/>");
    put(&mut now, CONTENT_TYPES, &types);
    for out in [restored(&old, &ours("One"), &now), merging(&old, &ours("One"), &now)] {
        assert!(out.parts.alike(&now) && out.own.values().all(|why| *why == Why::Dangling), "{:?}", out.own);
    }
}

#[test]
fn a_copy_of_a_slide_with_a_diagram_has_data_of_its_own() {
    let (first, copy) = ("slides/slide1.xml", "slides/slide3.xml");
    let old = with_diagram(file(), &[(first, "One", "rId2", "rId6")], "rId6", " dirty=\"0\"");
    let base = with_diagram(written(), &[(first, "One", "rId1", "drawing1")], "drawing1", "");
    let mut now = with_diagram(written(), &[(first, "One", "rId1", "drawing1"), (copy, "One", "rId1", "drawing1")], "drawing1", "");
    put(&mut now, "deck.xml", "<deck><s id=\"rId1\"/><s id=\"rId2\"/><s id=\"rId3\"/></deck>");
    put(&mut now, "_rels/deck.xml.rels", &rels(&[("rId1", "slide", first), ("rId2", "slide", "slides/slide2.xml"), ("rId3", "slide", copy)]));
    let out = merging(&old, &base, &now);
    for name in [first, "slides/_rels/slide1.xml.rels", "diagrams/data1.xml"] {
        assert!(same(&out.parts, &old, name), "{name}");
    }
    assert_eq!(diagram_of(&out.parts, first), ("diagrams/data1.xml".to_owned(), true));
    assert_eq!(diagram_of(&out.parts, copy), ("diagrams/data2.xml".to_owned(), true));
    assert!(sound(&out.parts));
    assert_eq!(Types::read(&out.parts).unwrap().of("diagrams/data2.xml"), Some("app/data+xml"));
    // A name that the file has as that of a folder is not free.
    let notes = "diagrams/data2.xml/notes.xml";
    let mut old = old;
    put(&mut old, notes, "<notes>Keep me</notes>");
    put(&mut old, "_rels/.rels", &rels(&[("rId1", "officeDocument", "deck.xml"), ("rId9", "notes", notes)]));
    let types = text(&old, CONTENT_TYPES).replace("</Types>", &format!("<Override PartName=\"/{notes}\" ContentType=\"app/notes+xml\"/></Types>"));
    put(&mut old, CONTENT_TYPES, &types);
    let out = merging(&old, &base, &now);
    assert!(same(&out.parts, &old, notes) && sound(&out.parts));
    assert_eq!(diagram_of(&out.parts, copy), ("diagrams/data3.xml".to_owned(), true));
}

#[test]
fn parts_are_called_otherwise_with_all_that_leads_to_them() {
    let mut own = Parts::default();
    let types = [("word/document.xml", "main"), ("word/header1.xml", "header")];
    put(&mut own, CONTENT_TYPES, &self::types(&types).replace("</Types>", "<Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/></Types>"));
    put(&mut own, "_rels/.rels", &rels(&[("rId1", "officeDocument", "word/document.xml")]));
    put(&mut own, "word/document.xml", "<document/>");
    put(&mut own, "word/_rels/document.xml.rels", &rels(&[("rId1", "header", "header1.xml#top"), ("rId2", "image", "media/image1.jpeg")]));
    put(&mut own, "word/header1.xml", "<hdr/>");
    put(&mut own, "word/_rels/header1.xml.rels", &rels(&[("rId1", "image", "media/image1.jpeg")]));
    put(&mut own, "word/media/image1.jpeg", "picture");
    let names = [("word/document.xml", "Doc/main.xml"), ("/word/Header1.xml", "Doc/parts/top.xml"), ("word/media/image1.jpeg", "word/media/a.jpg")];
    let names: BTreeMap<String, String> = names.map(|(was, is)| (was.to_owned(), is.to_owned())).into();
    let is = own.renamed(&names).unwrap();
    assert_eq!(
        is.names().collect::<Vec<_>>(),
        [
            CONTENT_TYPES,
            "_rels/.rels",
            "Doc/main.xml",
            "Doc/_rels/main.xml.rels",
            "Doc/parts/top.xml",
            "Doc/parts/_rels/top.xml.rels",
            "word/media/a.jpg"
        ]
    );
    assert!(text(&is, "_rels/.rels").contains("Target=\"Doc/main.xml\""));
    let main = text(&is, "Doc/_rels/main.xml.rels");
    assert!(main.contains("Target=\"parts/top.xml#top\"") && main.contains("Target=\"../word/media/a.jpg\""), "{main}");
    assert!(text(&is, "Doc/parts/_rels/top.xml.rels").contains("Target=\"../../word/media/a.jpg\""));
    let types = Types::read(&is).unwrap();
    assert_eq!(
        [types.of("doc/main.xml"), types.of("doc/parts/top.xml"), types.of("word/media/a.jpg")],
        [Some("app/main+xml"), Some("app/header+xml"), Some("image/jpeg")]
    );
    assert!(sound(&is));
    assert!(own.renamed(&BTreeMap::new()).unwrap().alike(&own), "nothing is another part's name");
    let both = BTreeMap::from([("word/header1.xml".to_owned(), "word/Document.xml".to_owned())]);
    assert!(own.renamed(&both).is_none(), "two parts of one name");
}

#[test]
fn a_new_part_takes_a_name_that_is_free() {
    let taken = |name: &str| !["word/header1.xml", "word/header2.xml", "a.b/picture", "x/v1.png"].contains(&name);
    let names = ["word/header1.xml", "word/header9.xml", "a.b/picture", "x/v1.png"].map(|like| free_name(like, taken));
    assert_eq!(names, ["word/header3.xml", "word/header9.xml", "a.b/picture1", "x/v2.png"]);
}

#[test]
fn a_part_is_said_to_be_of_another_type() {
    let mut parts = file();
    assert!(parts.set_type("Deck.xml", "app/template+xml") && !parts.set_type("other.xml", "app/deck+xml"));
    let table = text(&parts, CONTENT_TYPES);
    assert_eq!(Types::read(&parts).unwrap().of("deck.xml"), Some("app/template+xml"));
    assert_eq!(table.matches("/deck.xml").count(), 1, "{table}");
}
