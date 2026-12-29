//! Plain-text forms of a table, for its Copy menu: Markdown source and
//! CSV (RFC 4180 quoting). Pure text in, pure text out.

/// A table as Markdown source: header row, `---` separator, body rows.
/// Cell pipes are escaped and inner newlines become spaces, so the result
/// parses back as the same table.
pub(crate) fn table_to_markdown(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let cell = |row: &[String], index: usize| -> String {
        row.get(index)
            .map(|text| {
                text.replace('\n', " ")
                    .replace('\r', " ")
                    .replace('|', "\\|")
            })
            .unwrap_or_default()
    };
    let mut lines: Vec<String> = Vec::new();
    for (row_index, row) in rows.iter().enumerate() {
        let joined = (0..cols)
            .map(|index| cell(row, index))
            .collect::<Vec<_>>()
            .join(" | ");
        lines.push(format!("| {joined} |"));
        if row_index == 0 {
            let separator = (0..cols.max(1))
                .map(|_| "---")
                .collect::<Vec<_>>()
                .join(" | ");
            lines.push(format!("| {separator} |"));
        }
    }
    lines.join("\n")
}

/// One CSV field: quoted when it holds a comma, quote or newline, with
/// inner quotes doubled.
fn csv_field(text: &str) -> String {
    if text.contains(',') || text.contains('"') || text.contains('\n') || text.contains('\r') {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// A table as CSV: one row per line, fields quoted as needed.
pub(crate) fn table_to_csv(rows: &[Vec<String>]) -> String {
    rows.iter()
        .map(|row| {
            row.iter()
                .map(|cell| csv_field(cell))
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(data: &[&[&str]]) -> Vec<Vec<String>> {
        data.iter()
            .map(|row| row.iter().map(|cell| cell.to_string()).collect())
            .collect()
    }

    #[test]
    fn markdown_copy_has_header_separator_and_rows() {
        let text = table_to_markdown(&rows(&[&["Name", "Done"], &["build", "yes"]]));
        assert_eq!(text, "| Name | Done |\n| --- | --- |\n| build | yes |");
    }

    #[test]
    fn markdown_copy_escapes_pipes_and_flattens_newlines() {
        let text = table_to_markdown(&rows(&[&["a|b"], &["line1\nline2"]]));
        assert_eq!(text, "| a\\|b |\n| --- |\n| line1 line2 |");
    }

    #[test]
    fn csv_copy_quotes_commas_quotes_and_newlines() {
        let text = table_to_csv(&rows(&[
            &["plain", "has, comma"],
            &["say \"hi\"", "two\nlines"],
            &["", "crlf\r\nhere"],
        ]));
        assert_eq!(
            text,
            "plain,\"has, comma\"\n\"say \"\"hi\"\"\",\"two\nlines\"\n,\"crlf\r\nhere\""
        );
    }

    #[test]
    fn csv_copy_leaves_plain_fields_bare() {
        assert_eq!(table_to_csv(&rows(&[&["a", "b c"]])), "a,b c");
        assert_eq!(table_to_csv(&[]), "");
    }
}
