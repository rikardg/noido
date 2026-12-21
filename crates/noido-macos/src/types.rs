//! The type identifiers noido.app's Info.plist and the Open panel share.
//! Built on every platform: the plist is tested on all of them.

/// A PDF. The system's own.
pub const PDF: &str = "com.adobe.pdf";

/// An EPUB. The system's own.
pub const EPUB: &str = "org.idpf.epub-container";

/// A CBZ comic. noido's own: noido.app declares it.
pub const CBZ: &str = "io.github.rikardg.noido.cbz";

/// Markdown, by the identifier its inventor gave it. The system doesn't
/// declare it, so noido.app imports it.
pub const MARKDOWN: &str = "net.daringfireball.markdown";

/// Plain text, which markdown conforms to. The Open panel offers it;
/// noido.app doesn't claim it.
pub const PLAIN_TEXT: &str = "public.plain-text";
