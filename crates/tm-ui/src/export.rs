//! Clipboard formats used by the diagnostic views; no file or network I/O.
pub fn csv_line(out: &mut String, cells: impl IntoIterator<Item = impl AsRef<str>>) {
    for (i, v) in cells.into_iter().enumerate() {
        if i != 0 {
            out.push(',');
        }
        let s = v.as_ref();
        if s.contains([',', '"', '\r', '\n']) {
            out.push('"');
            for c in s.chars() {
                if c == '"' {
                    out.push('"');
                }
                out.push(c);
            }
            out.push('"');
        } else {
            out.push_str(s);
        }
    }
    out.push_str("\r\n");
}
pub fn tsv_line(out: &mut String, cells: impl IntoIterator<Item = impl AsRef<str>>) {
    for (i, v) in cells.into_iter().enumerate() {
        if i != 0 {
            out.push('\t');
        }
        let s = v.as_ref();
        if s.contains(['\t', '\r', '\n']) {
            out.extend(s.chars().map(|c| {
                if matches!(c, '\t' | '\r' | '\n') {
                    ' '
                } else {
                    c
                }
            }));
        } else {
            out.push_str(s);
        }
    }
    out.push_str("\r\n");
}
