use std::io::Write;

use super::super::read::Contents;
use super::*;

/// An archive of `files`, packed.
fn packed(files: &[(&str, &str)]) -> Vec<u8> {
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (name, text) in files {
        let mut packer = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        packer.write_all(text.as_bytes()).unwrap();
        let data = packer.finish().unwrap();
        let at = out.len() as u32;
        let mut head = [0u8; 46];
        head[..4].copy_from_slice(b"PK\x01\x02");
        head[10..12].copy_from_slice(&8u16.to_le_bytes());
        head[20..24].copy_from_slice(&(data.len() as u32).to_le_bytes());
        head[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        head[42..46].copy_from_slice(&at.to_le_bytes());
        list.extend(head);
        list.extend(name.as_bytes());
        let mut local = [0u8; 30];
        local[..4].copy_from_slice(b"PK\x03\x04");
        local[26..28].copy_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend(local);
        out.extend(name.as_bytes());
        out.extend(data);
    }
    let mut end = [0u8; 22];
    end[..4].copy_from_slice(b"PK\x05\x06");
    end[16..20].copy_from_slice(&(out.len() as u32).to_le_bytes());
    out.extend(list);
    out.extend(end);
    out
}

fn shown(name: &str, bytes: &[u8]) -> Option<Preview> {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    super::super::read::read(&path, 80)
}

fn words(name: &str, bytes: &[u8]) -> String {
    match shown(name, bytes).unwrap().contents {
        Contents::Markdown(text) => text,
        other => panic!("not Markdown: {other:?}"),
    }
}

#[test]
fn a_document_keeps_its_headings_lists_and_tables() {
    let body = r#"<w:document xmlns:w="w"><w:body>
<w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Plan</w:t></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">Costs 5 * 2, </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>now</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="1"/></w:numPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p>
<w:p><w:r><w:t>After</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:p><w:r><w:t>A|B</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl>
</w:body></w:document>"#;
    let text = words("a.docx", &packed(&[("word/document.xml", body)]));
    assert_eq!(text, "## Plan\n\nCosts 5 \\* 2, **now**\n\n  - one\n\nAfter\n\n\n| A\\|B |  |\n| --- | --- |");
}

#[test]
fn slides_come_in_the_order_they_are_shown() {
    let slide = |title: &str, line: &str| {
        format!(r#"<p:sld xmlns:p="p" xmlns:a="a"><p:sp><p:ph type="title"/><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:sp><p:sp><a:p><a:r><a:t>{line}</a:t></a:r></a:p></p:sp></p:sld>"#)
    };
    let files = packed(&[
        ("ppt/presentation.xml", r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldId id="256" r:id="rId9"/><p:sldId id="257" r:id="rId3"/></p:presentation>"#),
        ("ppt/_rels/presentation.xml.rels", r#"<Relationships><Relationship Id="rId3" Target="slides/slide1.xml"/><Relationship Id="rId9" Target="slides/slide2.xml"/></Relationships>"#),
        ("ppt/slides/slide1.xml", &slide("Last", "bye")),
        ("ppt/slides/slide2.xml", &slide("First", "hello")),
    ]);
    assert_eq!(words("a.pptx", &files), "## 1 · First\n\n- hello\n\n## 2 · Last\n\n- bye");
}

#[test]
fn a_sheet_is_a_table_with_every_cell_in_its_column() {
    let book = |more: &str| format!(r#"<workbook xmlns:r="r"><sheets><sheet name="Sales" r:id="rId1"/>{more}</sheets></workbook>"#);
    let sheet = r#"<worksheet><sheetData><row><c r="A1" t="s"><v>1</v></c><c r="C1" t="inlineStr"><is><t>Paid</t></is></c></row><row><c r="A2"><v>42.5</v></c><c r="C2" t="b"><v>1</v></c></row></sheetData></worksheet>"#;
    let rels = r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#;
    let strings = "<sst><si><t>x</t></si><si><r><t>Tot</t></r><r><t>al</t></r></si></sst>";
    let files = |more: &str| {
        packed(&[
            ("xl/workbook.xml", &book(more)),
            ("xl/_rels/workbook.xml.rels", rels),
            ("xl/sharedStrings.xml", strings),
            ("xl/worksheets/sheet1.xml", sheet),
        ])
    };
    let Contents::Table(rows) = shown("a.xlsx", &files("")).unwrap().contents else { panic!() };
    assert_eq!(*rows, [["Total", "", "Paid"], ["42.5", "", "TRUE"]]);
    let two = words("a.xlsx", &files(r#"<sheet name="Again" r:id="rId1"/><sheet name="Not" state="hidden" r:id="rId1"/>"#));
    assert!(two.starts_with("## Sales\n\n| Total |  | Paid |") && two.contains("## Again") && !two.contains("Not"));
}

#[test]
fn a_notebook_shows_its_words_code_and_what_it_printed() {
    let book = r##"{"metadata":{"language_info":{"name":"python"}},"cells":[
{"cell_type":"markdown","source":["# Sales\n","All of it"]},
{"cell_type":"code","source":"print(1)","outputs":[{"output_type":"stream","text":["\u001b[31m1\u001b[0m\n"]}]}]}"##;
    assert_eq!(
        words("a.ipynb", book.as_bytes()),
        "# Sales\nAll of it\n\n```python\nprint(1)\n```\n\n```text\n1\n```"
    );
}

#[test]
fn a_broken_one_shows_nothing() {
    assert_eq!(shown("a.docx", b"PK not really"), None);
    let whole = packed(&[("word/document.xml", "<w:document")]);
    assert_eq!(shown("a.docx", &whole), None);
    assert_eq!(shown("a.xlsx", &whole), None);
    assert_eq!(shown("a.ipynb", b"{}"), None);
    for cut in [5, 40, whole.len() - 30] {
        assert_eq!(shown("a.docx", &whole[..cut]), None);
    }
}

#[test]
fn a_sheet_shows_its_dates_shares_and_what_is_not_worked_out_yet() {
    let sheet = r#"<worksheet><sheetData>
<row r="1"><c r="A1" s="1"><v>46357</v></c><c r="B1" s="2"><v>0.25</v></c><c r="C1"><f>SUM(A1:B1)</f><v></v></c></row>
</sheetData></worksheet>"#;
    let book = packed(&[
        ("xl/workbook.xml", r#"<workbook xmlns:r="r"><sheets><sheet name="A" r:id="r1"/><sheet name="B" r:id="r1"/></sheets></workbook>"#),
        ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/></Relationships>"#),
        ("xl/styles.xml", r#"<styleSheet><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="9"/></cellXfs></styleSheet>"#),
        ("xl/worksheets/sheet1.xml", sheet),
    ]);
    let text = words("a.xlsx", &book);
    assert!(text.contains("2026-12-01 | 25% | =SUM(A1:B1)"), "{text}");
}

#[test]
fn a_notebooks_error_is_told_line_by_line_and_once() {
    let book = r#"{"cells":[{"cell_type":"code","source":"x","outputs":[
{"output_type":"error","ename":"E","evalue":"bad","traceback":["one","E: bad"]}]}]}"#;
    let text = words("a.ipynb", book.as_bytes());
    assert!(text.contains("one\nE: bad\n```"), "{text}");
}
