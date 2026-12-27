//! PDFs made in a test, for what no fixture shows.

use hayro::hayro_syntax::Pdf;

/// A PDF of `objects`, numbered from 1; the first is its catalog.
pub(crate) fn pdf_of(objects: &[String]) -> Pdf {
    Pdf::new(bytes_of(objects)).unwrap()
}

/// The file [`pdf_of`] reads.
pub(crate) fn bytes_of(objects: &[String]) -> Vec<u8> {
    let mut out = String::from("%PDF-1.7\n");
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{body}\nendobj\n", i + 1));
    }
    let xref = out.len();
    let size = objects.len() + 1;
    out.push_str(&format!("xref\n0 {size}\n0000000000 65535 f \n"));
    for offset in offsets {
        out.push_str(&format!("{offset:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    ));
    out.into_bytes()
}
