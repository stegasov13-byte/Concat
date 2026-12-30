// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Tables as a file for Excel.
//!
//! An .xlsx is a few texts in a zip. They go in as they are, unpacked, so
//! that nothing is needed to write them but their sums.

/// What is in a cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    /// Nothing.
    Empty,
    /// A text, which is never taken for a formula.
    Text(String),
    /// A whole number, with its thousands set apart.
    Count(u64),
    /// A number with one digit after the point.
    Number(f64),
    /// A day, "2026-12-30".
    Day(String),
    /// An address to press on.
    Link(String),
}

/// One table: its name, its columns with how wide they are in letters, and
/// its rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    /// What its tab says.
    pub name: String,
    /// The columns.
    pub columns: Vec<(String, u32)>,
    /// The rows under them.
    pub rows: Vec<Vec<Cell>>,
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // A cell holds no more than this.
    for letter in text.chars().take(16_000) {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\t' => out.push(letter),
            letter if letter.is_control() || "\u{fffe}\u{ffff}".contains(letter) => {}
            letter => out.push(letter),
        }
    }
    out
}

/// A column's letters: A, B … Z, AA.
fn letters(mut column: usize) -> String {
    let mut name = String::new();
    loop {
        name.insert(0, char::from(b'A' + (column % 26) as u8));
        if column < 26 {
            return name;
        }
        column = column / 26 - 1;
    }
}

/// The day as Excel counts it, from the end of 1899.
fn serial(day: &str) -> Option<i64> {
    let mut parts = day.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, date) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1900..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&date) {
        return None;
    }
    // Years counted from March, as the odd day is then the last of one.
    let (year, month) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + date - 1;
    // The first of March of the year 0 to the 30th of December 1899.
    Some(days - 693_899)
}

fn sheet(sheet: &Sheet) -> String {
    let last = letters(sheet.columns.len().max(1) - 1);
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
         <sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" \
         activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews><cols>",
    );
    for (at, (_, width)) in sheet.columns.iter().enumerate() {
        let at = at + 1;
        out.push_str(&format!(
            "<col min=\"{at}\" max=\"{at}\" width=\"{width}\" customWidth=\"1\"/>"
        ));
    }
    out.push_str("</cols><sheetData><row r=\"1\">");
    let text = |place: &str, style: u8, text: &str| {
        format!(
            "<c r=\"{place}\" s=\"{style}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
            escaped(text)
        )
    };
    for (at, (title, _)) in sheet.columns.iter().enumerate() {
        out.push_str(&text(&format!("{}1", letters(at)), 1, title));
    }
    out.push_str("</row>");
    for (row, cells) in sheet.rows.iter().enumerate() {
        let row = row + 2;
        out.push_str(&format!("<row r=\"{row}\">"));
        for (at, cell) in cells.iter().enumerate() {
            let place = format!("{}{row}", letters(at));
            out.push_str(&match cell {
                Cell::Empty => String::new(),
                Cell::Text(said) => text(&place, 0, said),
                Cell::Count(count) => format!("<c r=\"{place}\" s=\"2\"><v>{count}</v></c>"),
                Cell::Number(number) if number.is_finite() => {
                    format!("<c r=\"{place}\" s=\"3\"><v>{number}</v></c>")
                }
                Cell::Number(_) => String::new(),
                Cell::Day(day) => match serial(day) {
                    Some(days) => format!("<c r=\"{place}\" s=\"4\"><v>{days}</v></c>"),
                    None => text(&place, 0, day),
                },
                // A longer one is more than a formula takes.
                Cell::Link(link) if link.len() <= 250 && !link.contains('"') => {
                    let link = escaped(link);
                    format!(
                        "<c r=\"{place}\" s=\"5\" t=\"str\"><f>HYPERLINK(&quot;{link}&quot;)</f>\
                         <v>{link}</v></c>"
                    )
                }
                Cell::Link(link) => text(&place, 0, link),
            });
        }
        out.push_str("</row>");
    }
    out.push_str(&format!(
        "</sheetData><autoFilter ref=\"A1:{last}{}\"/></worksheet>",
        sheet.rows.len() + 1
    ));
    out
}

const STYLES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<numFmts count=\"2\"><numFmt numFmtId=\"164\" formatCode=\"#,##0.0\"/>\
<numFmt numFmtId=\"165\" formatCode=\"yyyy\\-mm\\-dd\"/></numFmts>\
<fonts count=\"3\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font>\
<font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font>\
<font><u/><sz val=\"11\"/><color rgb=\"FF0563C1\"/><name val=\"Calibri\"/></font></fonts>\
<fills count=\"3\"><fill><patternFill patternType=\"none\"/></fill>\
<fill><patternFill patternType=\"gray125\"/></fill><fill><patternFill patternType=\"solid\">\
<fgColor rgb=\"FFE7E6E6\"/><bgColor indexed=\"64\"/></patternFill></fill></fills>\
<borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>\
<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
<cellXfs count=\"6\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>\
<xf numFmtId=\"0\" fontId=\"1\" fillId=\"2\" borderId=\"0\" xfId=\"0\" applyFont=\"1\" applyFill=\"1\"/>\
<xf numFmtId=\"3\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>\
<xf numFmtId=\"164\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>\
<xf numFmtId=\"165\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>\
<xf numFmtId=\"0\" fontId=\"2\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/></cellXfs>\
</styleSheet>";

/// The file with `sheets`, one tab for each.
pub fn workbook(sheets: &[Sheet]) -> Vec<u8> {
    const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
    const KIND: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    const PLACE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    let mut kinds = String::new();
    let mut tabs = String::new();
    let mut links = String::new();
    let mut files = Vec::new();
    for (at, table) in sheets.iter().enumerate() {
        let at = at + 1;
        // Neither longer nor with these does Excel open it.
        let name: String = table
            .name
            .chars()
            .map(|letter| {
                if "[]:*?/\\'".contains(letter) {
                    ' '
                } else {
                    letter
                }
            })
            .take(31)
            .collect();
        kinds.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{at}.xml\" ContentType=\"{KIND}.worksheet+xml\"/>"
        ));
        tabs.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{at}\" r:id=\"rId{at}\"/>",
            escaped(&name)
        ));
        links.push_str(&format!(
            "<Relationship Id=\"rId{at}\" Type=\"{PLACE}/worksheet\" Target=\"worksheets/sheet{at}.xml\"/>"
        ));
        files.push((format!("xl/worksheets/sheet{at}.xml"), sheet(table)));
    }
    let styles = sheets.len() + 1;
    let mut all = vec![
        (
            "[Content_Types].xml".to_owned(),
            format!(
                "{HEAD}<Types xmlns=\"{PACKAGE}/content-types\"><Default Extension=\"rels\" \
                 ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
                 <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
                 <Override PartName=\"/xl/workbook.xml\" ContentType=\"{KIND}.sheet.main+xml\"/>\
                 <Override PartName=\"/xl/styles.xml\" ContentType=\"{KIND}.styles+xml\"/>{kinds}</Types>"
            ),
        ),
        (
            "_rels/.rels".to_owned(),
            format!(
                "{HEAD}<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" \
                 Type=\"{PLACE}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
            ),
        ),
        (
            "xl/workbook.xml".to_owned(),
            format!(
                "{HEAD}<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
                 xmlns:r=\"{PLACE}\"><sheets>{tabs}</sheets></workbook>"
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels".to_owned(),
            format!(
                "{HEAD}<Relationships xmlns=\"{PACKAGE}/relationships\">{links}<Relationship \
                 Id=\"rId{styles}\" Type=\"{PLACE}/styles\" Target=\"styles.xml\"/></Relationships>"
            ),
        ),
        ("xl/styles.xml".to_owned(), STYLES.to_owned()),
    ];
    all.append(&mut files);
    zipped(&all)
}

fn sum(bytes: &[u8]) -> u32 {
    let table: [u32; 256] = std::array::from_fn(|at| {
        (0..8).fold(at as u32, |held, _| {
            (held >> 1) ^ (0xedb8_8320 & (held & 1).wrapping_neg())
        })
    });
    !bytes.iter().fold(!0, |held: u32, byte| {
        (held >> 8) ^ table[((held ^ u32::from(*byte)) & 0xff) as usize]
    })
}

/// `files` in a zip, as they are.
fn zipped(files: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut list = Vec::new();
    for (name, text) in files {
        let from = out.len() as u32;
        let size = (text.len() as u32).to_le_bytes();
        let mut facts = Vec::new();
        // Version 2.0, names in UTF-8, not packed, the first day there is.
        for fact in [20_u16, 0x0800, 0, 0, 0x21] {
            facts.extend(fact.to_le_bytes());
        }
        facts.extend(sum(text.as_bytes()).to_le_bytes());
        facts.extend(size);
        facts.extend(size);
        facts.extend((name.len() as u16).to_le_bytes());
        facts.extend(0_u16.to_le_bytes());

        out.extend(0x0403_4b50_u32.to_le_bytes());
        out.extend(&facts);
        out.extend(name.as_bytes());
        out.extend(text.as_bytes());

        list.extend(0x0201_4b50_u32.to_le_bytes());
        list.extend(20_u16.to_le_bytes());
        list.extend(&facts);
        list.extend([0; 10]);
        list.extend(from.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let begins = out.len() as u32;
    let count = (files.len() as u16).to_le_bytes();
    out.extend(&list);
    out.extend(0x0605_4b50_u32.to_le_bytes());
    out.extend([0; 4]);
    out.extend(count);
    out.extend(count);
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(begins.to_le_bytes());
    out.extend([0; 2]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_days_and_columns_are_as_they_should() {
        assert_eq!(sum(b"123456789"), 0xcbf4_3926);
        assert_eq!(serial("1900-03-01"), Some(61));
        assert_eq!(serial("2026-12-30"), Some(46_386));
        assert_eq!(serial("morgen"), None);
        assert_eq!(
            [0, 25, 26, 51, 52].map(letters),
            ["A", "Z", "AA", "AZ", "BA"]
        );
    }

    #[test]
    fn a_text_stays_a_text() {
        let out = sheet(&Sheet {
            name: "a".into(),
            columns: vec![("T".into(), 9)],
            rows: vec![vec![Cell::Text("=1+1 <b> & \u{1}\"Ja\"".into())]],
        });
        assert!(out.contains("inlineStr"));
        assert!(out.contains("=1+1 &lt;b&gt; &amp; &quot;Ja&quot;"));
        assert!(!out.contains("<f>"));
    }

    /// Writes a file for another program to open, where one is asked for.
    #[test]
    fn a_book_is_whole() {
        let book = workbook(&[
            Sheet {
                name: "Übersicht".into(),
                columns: vec![("Канал".into(), 20), ("Aufrufe".into(), 12)],
                rows: vec![vec![
                    Cell::Text("el.tarvelo".into()),
                    Cell::Count(1_234_567),
                ]],
            },
            Sheet {
                name: "el.tarvelo".into(),
                columns: vec![("Tag".into(), 12), ("s".into(), 8), ("Link".into(), 40)],
                rows: vec![vec![
                    Cell::Day("2026-12-30".into()),
                    Cell::Number(61.1),
                    Cell::Link("https://www.instagram.com/p/x/?a=1&b=2".into()),
                ]],
            },
        ]);
        assert!(book.starts_with(b"PK\x03\x04"));
        if let Some(place) = std::env::var_os("CONCAT_TEST_BOOK") {
            std::fs::write(place, book).expect("written");
        }
    }
}
