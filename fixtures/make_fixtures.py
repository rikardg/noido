#!/usr/bin/env python3
"""Generate the test fixtures in this directory. Standard library only.

two-pages.pdf:
  page 0: 612x792 pt (Letter) with a black filled square at x 100-200, y 100-200
  page 1: 595x842 pt (A4) with /Rotate 90, blank

zero-pages.pdf: a catalog whose page tree is empty (/Kids [] /Count 0), as a
  damaged page tree reads: a valid PDF with no pages at all

text.pdf:
  page 0: 612x792 pt (Letter), Helvetica 12 pt (not embedded): "Hello World"
          with its baseline starting at (72, 700) in PDF space, then "noido"
          20 pt lower
  page 1: the same page with /Rotate 90

render-modes.pdf: one 612x792 pt page for each of the modes it uses,
  Helvetica 12 pt at (72, 700): page 0 mode 2 (fill and stroke) and page 1
  mode 6 (fill, stroke and clip) say "EAGLE EYE", page 2 mode 1 (stroke
  only) says "outline", page 3 mode 3 (invisible) says "secret", page 4
  fills "filled" and then strokes "stroked" 20 pt lower, page 5 fills "5"
  and strokes "3" in the same place as each other, the two digits being
  one width. Modes 2 and 6 draw the same glyphs twice, filled and then
  stroked, which is still one line of text.

links.pdf (no text):
  page 0: 612x792 pt with link annotations, in order:
    A  /Dest [page 1 /XYZ 72 600 null]              Rect 72 690 172 710
    B  GoTo (tree.name): /Names /Dests tree, under /Kids, [page 1 /FitH 500]
                                                    Rect 72 660 172 680
    C  /Dest /OldName: catalog /Dests, << /D [page 1 /Fit] >>
                                                    Rect 72 630 172 650
    D  URI https://example.org/ with two /QuadPoints (y 610-620 x 72-300,
       y 580-590 x 72-150)                          Rect 72 580 300 620
    E  GoTo (missing), unresolvable                 Rect 72 550 172 570
    F  GoToR to other.pdf                           Rect 72 520 172 540
    G  /Dest [page 2 /XYZ 100 null 0]               Rect 72 490 172 510
    H  /Dest [page 1 /FitR 100 200 300 400], half off the page
                                                    Rect 500 760 700 800
    I  /Dest [the catalog, not a page /Fit]         Rect 72 460 172 480
    J  a /Text annotation, not a link
    K  /Dest [7 /Fit], a page number past the end   Rect 72 400 172 420
    L  GoTo (sec.1): /Names /Dests tree, [page 1 /XYZ 90 700 null], as
       hyperref makes them                          Rect 72 370 172 390
    M  URI https://example.org/a/long/address, wrapped over two lines:
       M on the first                               Rect 72 340 300 360
    N  and N, the same URI, on the second           Rect 72 310 150 330
    O  /Dest (missing), unresolvable, and /A: URI https://example.org/
                                                    Rect 72 280 172 300
    P  /Dest [page 1 /Fit] and /A: the same URI     Rect 72 250 172 270
    Q  /Dest (missing) and /A: Launch               Rect 72 220 172 240
    R  /Dest [page 0 /XYZ 72 600 null], its own page
                                                    Rect 72 190 172 210
    S  the same in an object of its own             Rect 72 160 172 180
  page 1: 612x792 pt, no annotations
  page 2: 595x842 pt with /Rotate 90, no annotations

page-buttons.pdf: four 612x792 pt pages that say "Page 1" to "Page 4", each
  with four /Named links on their words: Next, Previous, First, Last. Page 0
  has more, one to a line: GoToR to page 2 of page-labels.pdf, to the place
  tree.name in links.pdf and to missing.pdf; then ones that are no links: GoToR
  to sample.md and to a share on another host, Launch of text.pdf and /Named
  /Print

cropped-links.pdf (no text), both pages 612x792 pt with
  /CropBox [50 50 562 742], so 512x692 pt as shown:
  page 0:
    A  /Dest [page 1 /XYZ 72 600 null]              Rect 72 690 172 710
    B  /Dest [page 0 /XYZ 72 600 null], over the crop box's left and top
       edges                                        Rect 30 730 172 760
    C  /Dest [page 0 /Fit], outside the crop box    Rect 72 750 172 770
  page 1: /Rotate 90, 692x512 pt as shown
    A  /Dest [page 0 /XYZ 72 600 null]              Rect 72 690 172 710

properties.pdf (PDF 1.7, no text):
  info: /Title (Info Title), /Author "\u00c5sa Olson" in UTF-16BE,
        /Keywords "caf\u00e9 \u2014 menu" in PDFDocEncoding,
        /CreationDate D:20240305142201+01'00', /Producer (make_fixtures.py)
  XMP (uncompressed): dc:title "XMP Title" and dc:creator (losing to info),
        dc:description "XMP subject", xmp:CreatorTool "XMP Writer 1.0" as
        an attribute, xmp:ModifyDate 2024-06-01T09:30:00-04:00
  catalog: /MarkInfo << /Marked true >>, an outline with one item
  fonts:
    page 0: F1 Helvetica (Type1, not embedded), F2 ABCDEF+MinionPro-It
            (Type1, /FontFile3), F3 GHIJKL+NotoSans-Bold (Type0, its
            CIDFontType2 has /FontFile2), F5 a Type3 font with no name;
            form X1, whose fonts are F4 TimesNewRomanPSMT (TrueType, a
            descriptor without a font file) and whose own /XObject has X1
            again
    page 1: F1 and X1 again

black.pdf:
  page 0: 612x792 pt (Letter), filled black edge to edge
  page 1: the same page with /Rotate 90

type3.pdf:
  page 0: 612x792 pt (Letter), one Type 3 font whose glyphs are content
          streams: each of "a", "b" and "c" is a quarter em wide
          (FontMatrix 0.001, /Widths 250), drawn at 12 pt starting at (72, 700)

tiling.pdf:
  page 0: 612x792 pt, filled with a tiling pattern of one 10x10 pt red cell
          repeated every 99999 pt: a tile far smaller than its step, so only
          one tile shows. Sizing a tile by its step overflows a 16-bit
          dimension (hayro 0.8 asked vello for a 65535-px square and
          panicked on every page like it)

shared-names.pdf:
  page 0: 612x792 pt with one link, GoTo (nowhere); the /Names /Dests tree
          is 40 nodes without /Limits, each with the next twice as /Kids:
          2^39 paths through 40 objects

page-labels.pdf: 12 blank pages; /PageLabels is a number tree with /Kids:
  first kid: 1 lower roman, 3 prefix "A " (its space kept) decimal from 5, 5 prefix "Cover"
             alone, 7 an empty range
  second kid: 8 upper roman from 4, 9 lower letters from 27, 10 upper letters
              with /St 0, 11 decimal; and /Kids back to the root, a cycle
  page 0 comes before the first range

outline.pdf: 5 pages at 612x792 pt with this outline:
  Chapter 1      /Dest [p0 /XYZ 72 700 null], /Count 2
    Section 1.1  /A GoTo (sec), in the /Names tree, to [p1 /FitH 600], /Count 1
      Deep       /Dest [p2 /Fit]
    Section 1.2  /Dest [p0 /XYZ 72 700 null]
  Chapter 2      /A URI https://example.org/, /Count -1
    Hidden       /Dest [p3 /Fit]
  Part           no target, /Count 1
    Unresolved   /Dest (nowhere)
  "\u00c5sa" in UTF-16BE, /Dest [p4 /Fit]
  an empty title, no target
  "Two\n  lines", /A GoToR to other.pdf, page 0
  Cycle A        /Dest [p0 /Fit], no /Count, /Next Cycle B
  Cycle B        /Next Cycle A (a /Next cycle), /First Chapter 1 (a /First cycle)

outline-empty.pdf: one page; /Outlines has no /First

outline-deep.pdf: one page; 70 outline items, each the only child of the one
  before

mixed-sizes.pdf: four blank pages: three of 595x842 pt and one of 1190x1684 pt
  (twice the size, so scale to fit shrinks it to half)

comic.cbz: four pages in "pages/", named 1, 2, 10 and 11, so natural order
  differs from lexical; 10 is 20x30 px, the others 10x15. ComicInfo.xml has
  a title, writer, summary, genre and date; notes.txt and a __MACOSX entry
  are there to be ignored.

comic-deflated.cbz: the same pages and metadata, deflated rather than stored.
comic-alpha.cbz: one 2x2 RGBA page, 200/100/50 at alpha 128.
comic-oriented.cbz: one 2x1 page, red left and blue right, whose eXIf chunk
  says Orientation 6 (turn 90° clockwise): shown 1x2, red on top.
comic-broken.cbz: a good page, then a page whose IDAT is corrupt.
comic-damaged.cbz: a good page, then a PNG signature with no IHDR.
comic-duplicate.cbz: two entries named 1.png; the ZIP reader keeps one.
comic-empty.cbz: ComicInfo and notes, no pages.
comic-huge.cbz: an 8000x8000 IHDR with no page data.
comic-bad-info.cbz: an unclosed ComicInfo title.

images.md: pictures from pics/: a figure, one in the text, one in a link, one
  by reference, a missing and a web one, and one in a table cell. In pics/,
  "plate one.png" is 40x20 px, blue left and red right; dot.png is 8x8, black.

garden-diary.md: garden.md, which is written by hand, and after it 100 short
  entries of a diary: long enough that noido still looks for highlights in
  it when a test quits right after a change.

not-a-pdf.txt: a plain text file with no PDF header anywhere, so opening it
  as a PDF fails the way any other non-PDF does.

encrypted.pdf: one page, RC4 40-bit (/V 1 /R 2) with the user password
  "noido": a reader without that password can only say so.

encrypted-pubkey.pdf: one page, whose /Encrypt is a public-key
  (/Adobe.PubSec) dictionary that hayro does not support.

encrypted-damaged.pdf: one page, whose /Encrypt says Standard encryption but
  has neither an /O nor a /U entry, as a truncated file's might.

truncated.pdf: the header, an unfinished catalog and the page objects after
  it, as a stopped download leaves them: no xref, no trailer, no catalog
"""

import hashlib
import struct
import zipfile
import zlib
from pathlib import Path


def build_pdf(
    objects: list[bytes], info: int | None = None, trailer_extra: bytes = b""
) -> bytes:
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for number, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % number + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n" % (len(objects) + 1)
    out += b"0000000000 65535 f \n"
    for offset in offsets:
        out += b"%010d 00000 n \n" % offset
    info_entry = b" /Info %d 0 R" % info if info else b""
    out += b"trailer\n<< /Size %d /Root 1 0 R%s%s >>\n" % (
        len(objects) + 1,
        info_entry,
        trailer_extra,
    )
    out += b"startxref\n%d\n%%%%EOF\n" % xref
    return bytes(out)


# The standard security handler's padding, as the PDF spec defines it.
PASSWORD_PADDING = bytes(
    [
        0x28,
        0xBF,
        0x4E,
        0x5E,
        0x4E,
        0x75,
        0x8A,
        0x41,
        0x64,
        0x00,
        0x4E,
        0x56,
        0xFF,
        0xFA,
        0x01,
        0x08,
        0x2E,
        0x2E,
        0x00,
        0xB6,
        0xD0,
        0x68,
        0x3E,
        0x80,
        0x2F,
        0x0C,
        0xA9,
        0xFE,
        0x64,
        0x53,
        0x69,
        0x7A,
    ]
)


def rc4(key: bytes, data: bytes) -> bytes:
    """`data` run through RC4, which the 40-bit handler uses throughout."""
    state = list(range(256))
    j = 0
    for i in range(256):
        j = (j + state[i] + key[i % len(key)]) % 256
        state[i], state[j] = state[j], state[i]
    out = bytearray()
    i = j = 0
    for byte in data:
        i = (i + 1) % 256
        j = (j + state[i]) % 256
        state[i], state[j] = state[j], state[i]
        out.append(byte ^ state[(state[i] + state[j]) % 256])
    return bytes(out)


def pad_password(password: bytes) -> bytes:
    return (password + PASSWORD_PADDING)[:32]


def encrypt_for_object(number: int, key: bytes, data: bytes) -> bytes:
    """`data` as object `number` of generation 0 holds it when encrypted."""
    object_key = hashlib.md5(
        key + number.to_bytes(3, "little") + b"\x00\x00"
    ).digest()[: min(len(key) + 5, 16)]
    return rc4(object_key, data)


def encrypted_pdf(
    encrypt: bytes, key: bytes | None = None, trailer_extra: bytes = b""
) -> bytes:
    """One page, with `encrypt` as object 5 and the trailer's /Encrypt.

    `key` is the file encryption key, which encrypts the page's content; a
    document whose encryption cannot be read has nothing to encrypt.
    """
    content = b"0 0 0 rg 100 100 100 100 re f"
    if key is not None:
        content = encrypt_for_object(4, key, content)
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792]"
            b" /Contents 4 0 R >>",
            b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
            encrypt,
        ],
        trailer_extra=b" /Encrypt 5 0 R" + trailer_extra,
    )


def password_pdf() -> bytes:
    """One page encrypted with RC4 40-bit, its user password "noido"."""
    user, owner = b"noido", b"noido-owner"
    permissions = -44
    file_id = b"noido-encrypted-fixture"
    # PDF spec algorithms 3, 2 and 4, security handler revision 2.
    owner_entry = rc4(hashlib.md5(pad_password(owner)).digest()[:5], pad_password(user))
    key = hashlib.md5(
        pad_password(user) + owner_entry + struct.pack("<i", permissions) + file_id
    ).digest()[:5]
    user_entry = rc4(key, PASSWORD_PADDING)
    encrypt = b"<< /Filter /Standard /V 1 /R 2 /O <%s> /U <%s> /P %d >>" % (
        owner_entry.hex().encode(),
        user_entry.hex().encode(),
        permissions,
    )
    return encrypted_pdf(
        encrypt,
        key=key,
        trailer_extra=b" /ID [<%s> <%s>]"
        % (file_id.hex().encode(), file_id.hex().encode()),
    )


def pubkey_pdf() -> bytes:
    return encrypted_pdf(
        b"<< /Filter /Adobe.PubSec /SubFilter /adbe.pkcs7.s3 /V 4 /R 4"
        b" /Length 128 >>"
    )


def damaged_encryption_pdf() -> bytes:
    return encrypted_pdf(b"<< /Filter /Standard /V 1 /R 2 /P -44 >>")


def not_a_pdf() -> bytes:
    return b"This is not a PDF.\n\nIt is a plain text file, saved as one.\n"


def truncated_pdf() -> bytes:
    """A PDF cut off inside its catalog, as a stopped download leaves one."""
    return (
        b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n"
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R\n"
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n"
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792]"
        b" >>\nendobj\n"
    )


def two_pages() -> bytes:
    content = b"0 0 0 rg 100 100 100 100 re f"
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
            b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Rotate 90 >>",
        ]
    )


def zero_pages() -> bytes:
    """A PDF whose page tree holds no pages, as a damaged one may."""
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [] /Count 0 >>",
        ]
    )


def text() -> bytes:
    content = b"BT /F1 12 Tf 72 700 Td (Hello World) Tj 0 -20 Td (noido) Tj ET"
    page = (
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R"
        b" /Resources << /Font << /F1 4 0 R >> >>%s >>"
    )
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>",
            page % b"",
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica"
            b" /Encoding /WinAnsiEncoding >>",
            b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
            page % b" /Rotate 90",
        ]
    )


def render_modes() -> bytes:
    # Modes 2 and 6 stroke the glyphs they just filled; mode 1 only strokes;
    # mode 3 draws nothing, as an OCR text layer's glyphs are drawn. The
    # fourth page fills a line and then strokes another: a stroke of its own,
    # right after a fill, is text too. The fifth fills and strokes one glyph
    # box in the same place: its text is what tells them apart.
    lines = [
        b"2 Tr 72 700 Td (EAGLE EYE) Tj",
        b"6 Tr 72 700 Td (EAGLE EYE) Tj",
        b"1 Tr 72 700 Td (outline) Tj",
        b"3 Tr 72 700 Td (secret) Tj",
        b"0 Tr 72 700 Td (filled) Tj 0 -20 Td 1 Tr (stroked) Tj",
        b"0 Tr 1 0 0 1 72 700 Tm (5) Tj 1 0 0 1 72 700 Tm 1 Tr (3) Tj",
    ]
    font = 2 * len(lines) + 3
    kids = b" ".join(b"%d 0 R" % (3 + 2 * i) for i in range(len(lines)))
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [%s] /Count %d >>" % (kids, len(lines)),
    ]
    for i, line in enumerate(lines):
        page = 3 + 2 * i
        content = b"BT /F1 12 Tf " + line + b" ET"
        objects.append(
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents %d 0 R"
            b" /Resources << /Font << /F1 %d 0 R >> >> >>" % (page + 1, font)
        )
        objects.append(
            b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream"
        )
    objects.append(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica"
        b" /Encoding /WinAnsiEncoding >>"
    )
    return build_pdf(objects)


def tj() -> bytes:
    # A letter-spaced heading in one TJ array, as InDesign writes them,
    # then a plain Tj.
    content = (
        b"BT /F1 1 Tf 0.036 Tc 0.014 Tw 10.5 0 0 10.5 72 700 Tm"
        b" [(E)-69.6 (AG)-17.6 (L)-48.1 (E)-14 ( E)-51 (Y)-73.4 (E)] TJ"
        b" 0 Tc 0 Tw 0 -2 Td (next) Tj ET"
    )
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R"
            b" /Resources << /Font << /F1 4 0 R >> >> >>",
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica"
            b" /Encoding /WinAnsiEncoding >>",
            b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
        ]
    )


def links() -> bytes:
    annots = [
        b"<< /Type /Annot /Subtype /Link /Rect [72 690 172 710] /Dest [4 0 R /XYZ 72 600 null] >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 660 172 680] /A << /S /GoTo /D (tree.name) >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 630 172 650] /Dest /OldName >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 580 300 620]"
        b" /QuadPoints [72 620 300 620 72 610 300 610 72 590 150 590 72 580 150 580]"
        b" /A << /S /URI /URI (https://example.org/) >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 550 172 570] /A << /S /GoTo /D (missing) >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 520 172 540]"
        b" /A << /S /GoToR /F (other.pdf) /D [0 /Fit] >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 490 172 510] /Dest [5 0 R /XYZ 100 null 0] >>",
        b"<< /Type /Annot /Subtype /Link /Rect [500 760 700 800] /Dest [4 0 R /FitR 100 200 300 400] >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 460 172 480] /Dest [1 0 R /Fit] >>",
        b"<< /Type /Annot /Subtype /Text /Rect [72 430 92 450] /Contents (a note) >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 400 172 420] /Dest [7 /Fit] >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 370 172 390] /A << /S /GoTo /D (sec.1) >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 340 300 360]"
        b" /A << /S /URI /URI (https://example.org/a/long/address) >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 310 150 330]"
        b" /A << /S /URI /URI (https://example.org/a/long/address) >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 280 172 300] /Dest (missing)"
        b" /A << /S /URI /URI (https://example.org/) >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 250 172 270] /Dest [4 0 R /Fit]"
        b" /A << /S /URI /URI (https://example.org/) >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 220 172 240] /Dest (missing)"
        b" /A << /S /Launch /F (other.pdf) >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [72 190 172 210] /Dest [3 0 R /XYZ 72 600 null] >>",
        b"8 0 R",
    ]
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R /Names << /Dests 6 0 R >>"
            b" /Dests << /OldName << /D [4 0 R /Fit] >> >> >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [%s] >>"
            % b" ".join(annots),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Rotate 90 >>",
            b"<< /Kids [7 0 R] >>",
            b"<< /Limits [(sec.1) (tree.name)] /Names [(sec.1) [4 0 R /XYZ 90 700 null] (tree.name) [4 0 R /FitH 500]] >>",
            b"<< /Type /Annot /Subtype /Link /Rect [72 160 172 180] /Dest [3 0 R /XYZ 72 600 null] >>",
        ]
    )


def page_buttons() -> bytes:
    named = [(b"Next", b"NextPage"), (b"Previous", b"PrevPage")]
    named += [(b"First", b"FirstPage"), (b"Last", b"LastPage")]
    remote = b"/S /GoToR /F (%s) /D %s"
    more = [
        (b"Page labels, page 3", remote % (b"page-labels.pdf", b"[2 /Fit]")),
        (b"Links, at a named place", remote % (b"links.pdf", b"(tree.name)")),
        (b"A missing file", remote % (b"missing.pdf", b"[0 /Fit]")),
        (b"No link: markdown", remote % (b"sample.md", b"[0 /Fit]")),
        (b"No link: a share", remote % (b"//host.invalid/share/a.pdf", b"[0 /Fit]")),
        (b"No link: Launch", b"/S /Launch /F (text.pdf)"),
        (b"No link: Print", b"/S /Named /N /Print"),
    ]
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [4 0 R 6 0 R 8 0 R 10 0 R] /Count 4 >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica"
        b" /Encoding /WinAnsiEncoding >>",
    ]
    for page in range(4):
        lines = [(72, 700, b"Page %d" % (page + 1), None)]
        lines += [
            (72 + 100 * i, 660, text, b"/S /Named /N /" + name)
            for i, (text, name) in enumerate(named)
        ]
        if page == 0:
            lines += [
                (72, 620 - 30 * i, text, action)
                for i, (text, action) in enumerate(more)
            ]
        annots = b" ".join(
            b"<< /Type /Annot /Subtype /Link /Rect [%d %d %d %d] /A << %s >> >>"
            % (x, y - 4, x + 7 * len(text), y + 12, action)
            for x, y, text, action in lines
            if action
        )
        content = b"BT /F1 12 Tf %s ET" % b" ".join(
            b"1 0 0 1 %d %d Tm (%s) Tj" % (x, y, text) for x, y, text, _ in lines
        )
        objects += [
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents %d 0 R"
            b" /Resources << /Font << /F1 3 0 R >> >> /Annots [%s] >>"
            % (len(objects) + 2, annots),
            b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
        ]
    return build_pdf(objects)


def cropped_links() -> bytes:
    page = (
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792]"
        b" /CropBox [50 50 562 742]%s /Annots [%s] >>"
    )
    link = b"<< /Type /Annot /Subtype /Link /Rect [%s] /Dest [%s] >>"
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            page
            % (
                b"",
                b" ".join(
                    [
                        link % (b"72 690 172 710", b"4 0 R /XYZ 72 600 null"),
                        link % (b"30 730 172 760", b"3 0 R /XYZ 72 600 null"),
                        link % (b"72 750 172 770", b"3 0 R /Fit"),
                    ]
                ),
            ),
            page % (b" /Rotate 90", link % (b"72 690 172 710", b"3 0 R /XYZ 72 600 null")),
        ]
    )


def properties() -> bytes:
    xmp = (
        b'<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>\n'
        b'<x:xmpmeta xmlns:x="adobe:ns:meta/">\n'
        b'<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">\n'
        b'<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"'
        b' xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:CreatorTool="XMP Writer 1.0">\n'
        b'<dc:title><rdf:Alt><rdf:li xml:lang="x-default">XMP Title</rdf:li></rdf:Alt></dc:title>\n'
        b"<dc:creator><rdf:Seq><rdf:li>One</rdf:li><rdf:li>Two</rdf:li></rdf:Seq></dc:creator>\n"
        b'<dc:description><rdf:Alt><rdf:li xml:lang="x-default">XMP subject</rdf:li></rdf:Alt></dc:description>\n'
        b"<xmp:ModifyDate>2024-06-01T09:30:00-04:00</xmp:ModifyDate>\n"
        b"</rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>\n"
        b'<?xpacket end="w"?>'
    )
    author = "\u00c5sa Olson".encode("utf-16-be").hex().upper().encode()
    page = (
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792]"
        b" /Resources << /Font << %s >> /XObject << /X1 12 0 R >> >> >>"
    )
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >>"
            b" /Outlines 6 0 R /Metadata 7 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            page % b"/F1 8 0 R /F2 9 0 R /F3 10 0 R /F5 14 0 R",
            page % b"/F1 8 0 R",
            b"<< /Title (Info Title) /Author <FEFF%s> /Keywords (caf\\351 \\204 menu)"
            b" /CreationDate (D:20240305142201+01'00') /Producer (make_fixtures.py) >>"
            % author,
            b"<< /Type /Outlines /First 15 0 R /Last 15 0 R /Count 1 >>",
            b"<< /Type /Metadata /Subtype /XML /Length %d >>\nstream\n" % len(xmp)
            + xmp
            + b"\nendstream",
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            b"<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+MinionPro-It"
            b" /FontDescriptor << /Type /FontDescriptor /FontName /ABCDEF+MinionPro-It"
            b" /FontFile3 11 0 R >> >>",
            b"<< /Type /Font /Subtype /Type0 /BaseFont /GHIJKL+NotoSans-Bold"
            b" /Encoding /Identity-H /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2"
            b" /BaseFont /GHIJKL+NotoSans-Bold /FontDescriptor << /Type /FontDescriptor"
            b" /FontName /GHIJKL+NotoSans-Bold /FontFile2 11 0 R >> >>] >>",
            b"<< /Length 0 >>\nstream\n\nendstream",
            b"<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources"
            b" << /Font << /F4 13 0 R >> /XObject << /X1 12 0 R >> >> /Length 0 >>"
            b"\nstream\n\nendstream",
            b"<< /Type /Font /Subtype /TrueType /BaseFont /TimesNewRomanPSMT"
            b" /FontDescriptor << /Type /FontDescriptor /FontName /TimesNewRomanPSMT >> >>",
            b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0]"
            b" /CharProcs << >> /Encoding << /Differences [] >> /FirstChar 0 /LastChar 0"
            b" /Widths [0] >>",
            b"<< /Title (One) /Parent 6 0 R /Dest [3 0 R /Fit] >>",
        ],
        info=5,
    )


def black() -> bytes:
    content = b"0 0 0 rg 0 0 612 792 re f"
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
            b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Rotate 90"
            b" /Contents 4 0 R >>",
        ]
    )


def mixed_sizes() -> bytes:
    page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 %d %d] >>"
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R] /Count 4 >>",
            page % (595, 842),
            page % (595, 842),
            page % (595, 842),
            page % (1190, 1684),
        ]
    )


def type3() -> bytes:
    char_proc = b"250 0 d0"
    content = b"BT /F1 12 Tf 72 700 Td (abc) Tj ET"
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 6 0 R"
            b" /Resources << /Font << /F1 4 0 R >> >> >>",
            b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000]"
            b" /FontMatrix [0.001 0 0 0.001 0 0]"
            b" /CharProcs << /a 5 0 R /b 5 0 R /c 5 0 R >>"
            b" /Encoding << /Type /Encoding /Differences [97 /a /b /c] >>"
            b" /FirstChar 97 /LastChar 99 /Widths [250 250 250]"
            b" /Resources << >> >>",
            b"<< /Length %d >>\nstream\n" % len(char_proc) + char_proc + b"\nendstream",
            b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
        ]
    )


def tiling() -> bytes:
    cell = b"1 0 0 rg 0 0 10 10 re f"
    content = b"/Pattern cs /P1 scn 0 0 612 792 re f"
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R"
            b" /Resources << /Pattern << /P1 4 0 R >> >> >>",
            b"<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1"
            b" /BBox [0 0 10 10] /XStep 99999 /YStep 99999 /Resources << >>"
            b" /Length %d >>\nstream\n"
            % len(cell) + cell + b"\nendstream",
            b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
        ]
    )


def shared_names() -> bytes:
    depth = 40
    nodes = [
        b"<< /Kids [%d 0 R %d 0 R] >>" % (5 + i, 5 + i) for i in range(depth - 1)
    ] + [b"<< /Names [(other) [3 0 R /Fit]] >>"]
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R /Names << /Dests 4 0 R >> >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots"
            b" [<< /Type /Annot /Subtype /Link /Rect [72 690 172 710]"
            b" /A << /S /GoTo /D (nowhere) >> >>] >>",
        ]
        + nodes
    )


def page_labels() -> bytes:
    pages = range(12)
    kids = b" ".join(b"%d 0 R" % (3 + page) for page in pages)
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R /PageLabels 15 0 R >>",
            b"<< /Type /Pages /Kids [%s] /Count 12 >>" % kids,
        ]
        + [b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>" for _ in pages]
        + [
            b"<< /Kids [16 0 R 17 0 R] >>",
            b"<< /Limits [1 7] /Nums [1 << /S /r >> 3 << /P (A ) /S /D /St 5 >>"
            b" 5 << /P (Cover) >> 7 << >>] >>",
            b"<< /Limits [8 11] /Nums [8 << /S /R /St 4 >> 9 << /S /a /St 27 >>"
            b" 10 << /S /A /St 0 >> 11 << /S /D >>] /Kids [15 0 R] >>",
        ]
    )


def outline() -> bytes:
    first = 9  # The object number of the first outline item.
    # Name, then the dictionary's other entries, by name of what they link to.
    items = [
        ("ch1", b"(Chapter 1)", b"/Dest [3 0 R /XYZ 72 700 null] /Count 2", "root", {"First": "sec11", "Next": "ch2"}),
        ("sec11", b"(Section 1.1)", b"/A << /S /GoTo /D (sec) >> /Count 1", "ch1", {"First": "deep", "Next": "sec12"}),
        ("deep", b"(Deep)", b"/Dest [5 0 R /Fit]", "sec11", {}),
        ("sec12", b"(Section 1.2)", b"/Dest [3 0 R /XYZ 72 700 null]", "ch1", {}),
        ("ch2", b"(Chapter 2)", b"/A << /S /URI /URI (https://example.org/) >> /Count -1", "root", {"First": "hidden", "Next": "part"}),
        ("hidden", b"(Hidden)", b"/Dest [6 0 R /Fit]", "ch2", {}),
        ("part", b"(Part)", b"/Count 1", "root", {"First": "unresolved", "Next": "asa"}),
        ("unresolved", b"(Unresolved)", b"/Dest (nowhere)", "part", {}),
        ("asa", b"<FEFF00C500730061>", b"/Dest [7 0 R /Fit]", "root", {"Next": "empty"}),
        ("empty", b"()", b"", "root", {"Next": "two"}),
        ("two", b"(Two\\n  lines)", b"/A << /S /GoToR /F (other.pdf) /D [0 /Fit] >>", "root", {"Next": "cycle_a"}),
        ("cycle_a", b"(Cycle A)", b"/Dest [3 0 R /Fit]", "root", {"Next": "cycle_b"}),
        ("cycle_b", b"(Cycle B)", b"", "root", {"Next": "cycle_a", "First": "ch1"}),
    ]
    number = {item[0]: first + i for i, item in enumerate(items)} | {"root": 8}
    bodies = [
        b"<< /Title %s %s /Parent %d 0 R %s >>"
        % (
            title,
            rest,
            number[parent],
            b" ".join(
                b"/%s %d 0 R" % (key.encode(), number[to]) for key, to in links.items()
            ),
        )
        for _, title, rest, parent, links in items
    ]
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R /Outlines 8 0 R"
            b" /Names << /Dests << /Names [(sec) [4 0 R /FitH 600]] >> >> >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R 7 0 R] /Count 5 >>",
        ]
        + [b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>"] * 5
        + [b"<< /Type /Outlines /First %d 0 R /Last %d 0 R >>" % (first, number["cycle_b"])]
        + bodies
    )


def outline_empty() -> bytes:
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R /Outlines 4 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
            b"<< /Type /Outlines /Count 0 >>",
        ]
    )


def outline_deep() -> bytes:
    depth = 70
    first = 5
    items = [
        b"<< /Title (Level %d) /Dest [3 0 R /Fit] /Count 1 /Parent %d 0 R%s >>"
        % (
            i,
            first + i - 1 if i else 4,
            b" /First %d 0 R" % (first + i + 1) if i + 1 < depth else b"",
        )
        for i in range(depth)
    ]
    return build_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R /Outlines 4 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
            b"<< /Type /Outlines /First %d 0 R >>" % first,
        ]
        + items
    )


def comic_png_chunk(kind: bytes, data: bytes) -> bytes:
    return (
        struct.pack(">I", len(data))
        + kind
        + data
        + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    )


def comic_png_with(width: int, height: int, color_type: int, pixel: bytes) -> bytes:
    """A PNG of one solid colour, standard library only."""
    raw = (b"\x00" + pixel * width) * height
    return (
        b"\x89PNG\r\n\x1a\n"
        + comic_png_chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, color_type, 0, 0, 0))
        + comic_png_chunk(b"IDAT", zlib.compress(raw))
        + comic_png_chunk(b"IEND", b"")
    )


def comic_png(width: int, height: int, rgb: tuple[int, int, int]) -> bytes:
    return comic_png_with(width, height, 2, bytes(rgb))


def comic_png_rgba(width: int, height: int, rgba: tuple[int, int, int, int]) -> bytes:
    return comic_png_with(width, height, 6, bytes(rgba))


def comic_info() -> str:
    return (
        "<ComicInfo>"
        "<Title>The Test Comic</Title>"
        "<Writer>A. Writer</Writer>"
        "<Summary>Four pages, out of order.</Summary>"
        "<Genre>Test</Genre>"
        "<Year>2026</Year><Month>11</Month><Day>15</Day>"
        "</ComicInfo>"
    )


def write_zip_entry(
    z: zipfile.ZipFile,
    name: str,
    data: bytes | str,
    compress_type: int | None = None,
) -> None:
    """Write one ZIP entry stamped 1980-01-01, so regenerating is a no-op.

    ZipFile.writestr stamps the current time into an entry, which rewrote
    every ZIP fixture on every run. The rest matches what writestr gives an
    entry; only the timestamp differs.
    """
    info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
    info.compress_type = z.compression if compress_type is None else compress_type
    info.external_attr = 0o600 << 16
    z.writestr(info, data)


def comic(compression: int = zipfile.ZIP_STORED) -> bytes:
    """A CBZ whose page names sort naturally, with metadata and junk."""
    import io

    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", compression) as z:
        write_zip_entry(z, "ComicInfo.xml", comic_info())
        write_zip_entry(z, "pages/1.png", comic_png(10, 15, (255, 0, 0)))
        write_zip_entry(z, "pages/2.png", comic_png(10, 15, (0, 255, 0)))
        write_zip_entry(z, "pages/10.png", comic_png(20, 30, (0, 0, 255)))
        write_zip_entry(z, "pages/11.png", comic_png(10, 15, (255, 255, 255)))
        write_zip_entry(z, "notes.txt", "not a page")
        write_zip_entry(z, "__MACOSX/._1.png", b"\x00\x05\x16\x07AppleDouble junk")
    return out.getvalue()


def comic_alpha() -> bytes:
    """One 2x2 RGBA page: 200, 100, 50 at half alpha."""
    import io

    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
        write_zip_entry(z, "1.png", comic_png_rgba(2, 2, (200, 100, 50, 128)))
    return out.getvalue()


def comic_oriented() -> bytes:
    """One 2x1 page, red then blue, tagged EXIF Orientation 6."""
    import io

    # Big-endian TIFF: one IFD entry, Orientation (0x0112), SHORT, value 6.
    exif = b"MM\x00\x2a" + struct.pack(">IHHHIHHI", 8, 1, 0x0112, 3, 1, 6, 0, 0)
    raw = b"\x00" + bytes((255, 0, 0)) + bytes((0, 0, 255))
    png = (
        b"\x89PNG\r\n\x1a\n"
        + comic_png_chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 1, 8, 2, 0, 0, 0))
        + comic_png_chunk(b"eXIf", exif)
        + comic_png_chunk(b"IDAT", zlib.compress(raw))
        + comic_png_chunk(b"IEND", b"")
    )
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
        write_zip_entry(z, "1.png", png)
    return out.getvalue()


def comic_broken() -> bytes:
    """ComicInfo, a good first page, then a page whose IDAT is corrupt."""
    import io

    broken = bytearray(comic_png(10, 15, (0, 255, 0)))
    # IHDR is 8 signature + 25 bytes; IDAT's data starts at 41.
    broken[45] ^= 0xFF
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
        write_zip_entry(z, "ComicInfo.xml", comic_info())
        write_zip_entry(z, "1.png", comic_png(10, 15, (255, 0, 0)))
        write_zip_entry(z, "2.png", bytes(broken))
    return out.getvalue()


def comic_duplicate() -> bytes:
    """Two entries with one name: the reader keeps one page."""
    import io
    import warnings

    out = io.BytesIO()
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
            write_zip_entry(z, "1.png", comic_png(10, 15, (255, 0, 0)))
            write_zip_entry(z, "1.png", comic_png(10, 15, (0, 255, 0)))
    return out.getvalue()


def comic_damaged() -> bytes:
    """A good first page, then a page with a valid PNG signature and no IHDR."""
    import io

    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
        write_zip_entry(z, "1.png", comic_png(10, 15, (255, 0, 0)))
        write_zip_entry(z, "2.png", b"\x89PNG\r\n\x1a\n\x00\x00")
    return out.getvalue()


def comic_empty() -> bytes:
    """Metadata and notes, but no page at all."""
    import io

    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
        write_zip_entry(z, "ComicInfo.xml", comic_info())
        write_zip_entry(z, "notes.txt", "not a page")
    return out.getvalue()


def comic_huge() -> bytes:
    """A page whose IHDR says 8000x8000, with no data to decode."""
    import io

    ihdr = struct.pack(">IIBBBBB", 8000, 8000, 8, 2, 0, 0, 0)
    png = (
        b"\x89PNG\r\n\x1a\n"
        + comic_png_chunk(b"IHDR", ihdr)
        + comic_png_chunk(b"IDAT", zlib.compress(b"\x00\x00\x00\x00"))
        + comic_png_chunk(b"IEND", b"")
    )
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
        write_zip_entry(z, "1.png", png)
    return out.getvalue()


def comic_bad_info() -> bytes:
    """A page with an unclosed ComicInfo title."""
    import io

    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
        write_zip_entry(z, "ComicInfo.xml", "<ComicInfo><Title>unclosed")
        write_zip_entry(z, "1.png", comic_png(10, 15, (255, 0, 0)))
    return out.getvalue()


EPUB_NS = (
    'xmlns="http://www.w3.org/1999/xhtml" '
    'xmlns:epub="http://www.idpf.org/2007/ops"'
)


def epub_xhtml(body: str) -> str:
    """A chapter as real books have it: a DOCTYPE and indented structure."""
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        "<!DOCTYPE html>\n"
        f"<html {EPUB_NS}>\n"
        "  <head>\n    <title>t</title>\n  </head>\n"
        f"  <body>\n{body}\n  </body>\n</html>\n"
    )


def epub_zip(files: list[tuple[str, bytes | str]], package_path: str) -> bytes:
    """An EPUB: mimetype first and stored, then the container, then `files`."""
    import io

    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        write_zip_entry(z, "mimetype", "application/epub+zip", zipfile.ZIP_STORED)
        write_zip_entry(
            z,
            "META-INF/container.xml",
            '<?xml version="1.0"?>'
            '<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
            f'<rootfiles><rootfile full-path="{package_path}" '
            'media-type="application/oebps-package+xml"/></rootfiles></container>',
        )
        for name, data in files:
            write_zip_entry(z, name, data)
    return out.getvalue()


def epub_book() -> bytes:
    ch1 = (
        "<h1>Chapter One</h1>"
        "<p>It was a <i>dark</i> and <b>stormy</b> night.</p>"
        '<p>See <a href="ch%202.xhtml#later">later</a>, and H<sub>2</sub>O<sup>1</sup>.</p>'
        "<hr/><ul><li>first</li><li>second</li></ul>"
        "<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>"
        "<pre>  two  spaces</pre>"
        '<p><img src="../images/f0001-01.png" alt="f0001-01"/></p>'
    )
    ch2 = (
        '<h1 id="top">Chapter Two</h1><p id="later">Later text.</p>'
        '<p>Back to <a href="ch1.xhtml">the start</a>, '
        '<a href="https://example.com/">the web</a> and '
        '<a href="../cover.png">a picture</a>.</p>'
    )
    nav = (
        '<nav epub:type="toc"><ol>'
        '<li><a href="text/ch1.xhtml">Chapter&nbsp;One</a></li>'
        '<li><a href="text/ch%202.xhtml#top">\n  Chapter\n  Two </a>'
        '<ol><li><a href="text/ch%202.xhtml#later">Later</a></li></ol></li>'
        '<li><a href="nowhere.xhtml">Missing</a></li>'
        "</ol></nav>"
    )
    opf = (
        '<?xml version="1.0"?>'
        '<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">'
        '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
        '<dc:identifier id="id">urn:uuid:1</dc:identifier>'
        "<dc:title>A Small Book</dc:title>"
        "<dc:creator>Ann Author</dc:creator><dc:creator>Bo Writer</dc:creator>"
        "<dc:language>sv</dc:language><dc:subject>Tests</dc:subject>"
        "</metadata><manifest>"
        '<item id="cover" href="cover.xhtml" media-type="application/xhtml+xml"/>'
        '<item id="coverimg" href="cover.png" media-type="image/png" properties="cover-image"/>'
        '<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>'
        '<item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>'
        '<item id="ch2" href="text/ch%202.xhtml" media-type="application/xhtml+xml"/>'
        '</manifest><spine><itemref idref="cover"/><itemref idref="ch1"/>'
        '<itemref idref="ch2"/></spine></package>'
    )
    cover = epub_xhtml(
        '<section epub:type="cover"><img src="cover.png" alt="Cover"/></section>'
    )
    return epub_zip(
        [
            ("OEBPS/content.opf", opf),
            ("OEBPS/cover.xhtml", cover),
            ("OEBPS/cover.png", comic_png(30, 40, (200, 0, 0))),
            ("OEBPS/nav.xhtml", epub_xhtml(nav)),
            ("OEBPS/text/ch1.xhtml", epub_xhtml(ch1)),
            ("OEBPS/text/ch 2.xhtml", epub_xhtml(ch2)),
        ],
        "OEBPS/content.opf",
    )


def epub_images() -> bytes:
    """Pictures of every kind: sizes, alpha, broken, cut, huge, missing."""
    cut = bytearray(comic_png(10, 10, (0, 255, 0)))
    # IHDR is 8 signature + 25 bytes; IDAT's data starts at 41.
    cut[45] ^= 0xFF
    huge = b"\x89PNG\r\n\x1a\n" + comic_png_chunk(
        b"IHDR", struct.pack(">IIBBBBB", 60000, 60000, 8, 2, 0, 0, 0)
    )
    images = [
        ("wide", comic_png(800, 100, (0, 0, 200))),
        ("tall", comic_png(100, 1000, (0, 150, 0))),
        ("small", comic_png(20, 20, (0, 120, 200))),
        ("dot", comic_png(8, 8, (0, 0, 0))),
        ("alpha", comic_png_rgba(2, 2, (200, 100, 50, 128))),
        ("plate", comic_png(60, 60, (120, 60, 0))),
        ("broken", b"\x89PNG\r\n\x1a\njunk, not a PNG at all"),
        ("cut", bytes(cut)),
        ("huge", huge),
    ]

    def img(name: str) -> str:
        return f'<img src="../img/{name}.png"'

    body = (
        f'<h1>{img("wide")} alt="Title Art"/></h1>'
        "<p>Before the figure.</p>"
        f'<p>{img("tall")} alt=""/></p>'
        f'<p><a href="#end">{img("small")} alt="small"/></a></p>'
        f'<p>A {img("dot")} alt="dot"/> bullet in text.</p>'
        f'<p>Chart: {img("wide")} alt="chart"/> and its caption.</p>'
        f'<p>{img("small")} width="40"/>{img("small")} width="40"/></p>'
        f'<p>{img("alpha")} alt="alpha" width="200"/></p>'
        f'<p>{img("broken")} alt="broken"/></p>'
        f'<p>{img("cut")} alt="cut"/></p>'
        f'<p>{img("huge")} alt="huge"/></p>'
        f'<p>{img("missing")} alt="missing"/></p>'
        '<div><svg xmlns="http://www.w3.org/2000/svg" '
        'xmlns:xlink="http://www.w3.org/1999/xlink">'
        '<image xlink:href="../img/small.png"/></svg></div>'
        '<p id="end">The end.</p>'
    )
    manifest = (
        '<item id="a" href="text/a.xhtml" media-type="application/xhtml+xml"/>'
        + "".join(
            f'<item id="{name}" href="img/{name}.png" media-type="image/png"/>'
            for name, _ in images
        )
    )
    opf = (
        '<?xml version="1.0"?>'
        '<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">'
        '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
        '<dc:identifier id="id">urn:uuid:2</dc:identifier>'
        "<dc:title>Pictures</dc:title><dc:language>en</dc:language>"
        f"</metadata><manifest>{manifest}</manifest>"
        '<spine><itemref idref="a"/><itemref idref="plate"/></spine></package>'
    )
    return epub_zip(
        [
            ("OEBPS/content.opf", opf),
            ("OEBPS/text/a.xhtml", epub_xhtml(body)),
        ]
        + [(f"OEBPS/img/{name}.png", data) for name, data in images],
        "OEBPS/content.opf",
    )


STYLED_CSS = """\
/* What a book says with its stylesheet alone. */
@page { margin: 5% }
body { margin: 0 5%; font: 1em/1.4 "Some Serif", serif; }
p { margin: 0; text-indent: 1.5em; text-align: justify; }
p.first { text-indent: 0; }
.it { font-style: italic; }
.sc { font-variant: small-caps; }
.plate { margin: 2em 0; }
.plate > p { text-align: center; text-indent: 0; }
p.entry { margin-left: 2em; text-indent: -2em; }
p.scene { margin-top: 1.5em; text-indent: 0; }
.gone { display: none; }
ul.plain { list-style-type: none; }
div.part { page-break-before: always; }
"""


def epub_styled() -> bytes:
    """A book whose looks are all in a stylesheet."""
    long = "The usual paragraph has an indent and no space above it, and is longer. "
    body = (
        f'<p class="first">Flush. {long}</p>\n'
        f'<p>Indented. {long}<span class="it">Slanted</span> and '
        '<span class="sc">Small</span>.</p>\n'
        '<div class="plate"><p>Centred line</p></div>\n'
        '<p class="entry">Hanging entry, which goes on for so long that it needs '
        "a second line, and this is it.</p>\n"
        '<p class="gone" id="gone">Hidden paragraph.</p>\n'
        f'<p class="scene">Scene. {long}</p>\n'
        '<div class="gone"><aside epub:type="footnote" id="note">'
        "<p>Hidden note.</p></aside></div>\n"
        "<blockquote><p>Quoted.</p></blockquote>\n"
        '<ul class="plain"><li>Unmarked</li></ul>\n'
        '<div class="part"></div>\n'
        "<p>Overleaf.</p>"
    )
    chapter = epub_xhtml(body).replace(
        "</head>", '<link rel="stylesheet" type="text/css" href="../style.css"/></head>'
    )
    items = (
        '<item id="c" href="text/c.xhtml" media-type="application/xhtml+xml"/>'
        '<item id="css" href="style.css" media-type="text/css"/>'
    )
    return epub_zip(
        [
            ("OEBPS/content.opf", epub2_opf(items, '<itemref idref="c"/>', "Styled Book")),
            ("OEBPS/style.css", STYLED_CSS),
            ("OEBPS/text/c.xhtml", chapter),
        ],
        "OEBPS/content.opf",
    )


def epub2_opf(items: str, spine: str, title: str = "Second Book") -> str:
    # The DOCTYPE older package files carry.
    return (
        '<?xml version="1.0"?>\n'
        '<!DOCTYPE package PUBLIC "+//ISBN 0-9673008-1-9//DTD OEB 1.2 Package//EN" '
        '"http://openebook.org/dtds/oeb-1.2/oebpk12.dtd">\n'
        '<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">'
        '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
        f'<dc:identifier id="id">urn:uuid:2</dc:identifier><dc:title>{title}</dc:title>'
        "<dc:creator>Cy Penn</dc:creator></metadata>"
        f"<manifest>{items}</manifest>"
        f'<spine toc="ncx">{spine}</spine></package>'
    )


def epub_book2() -> bytes:
    xhtml = "application/xhtml+xml"
    items = (
        '<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>'
        f'<item id="one" href="one.html" media-type="{xhtml}"/>'
        f'<item id="notes" href="notes.html" media-type="{xhtml}"/>'
        f'<item id="broken" href="broken.html" media-type="{xhtml}"/>'
        f'<item id="two" href="two.html" media-type="{xhtml}"/>'
    )
    spine = (
        '<itemref idref="one"/><itemref idref="notes" linear="no"/>'
        '<itemref idref="ghost"/><itemref idref="broken"/><itemref idref="two"/>'
    )
    ncx = (
        '<?xml version="1.0"?>\n'
        '<!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" '
        '"http://www.daisy.org/z3986/2005/ncx-2005-1.dtd">\n'
        '<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><navMap>'
        '<navPoint id="n1" playOrder="1"><navLabel><text>One</text></navLabel>'
        '<content src="one.html"/>'
        '<navPoint id="n2" playOrder="2"><navLabel><text>Notes</text></navLabel>'
        '<content src="notes.html#n1"/></navPoint></navPoint></navMap></ncx>'
    )
    one = (
        "\ufeff"
        + epub_xhtml(
            "<p>Hello&nbsp;world.</p>\n  \n"
            '<p>Note<a id="r1"/><sup><a href="notes.html#n1">1</a></sup> here.</p>\n'
            '<a id="end"/>'
        )
    ).encode()
    notes = epub_xhtml('<p id="n1">The note. <a href="one.html#end">Back</a></p>')
    broken = "<html><body><p>unclosed</body></html>"
    two = epub_xhtml("<p>Caf\u00e9</p>").encode("latin-1")
    return epub_zip(
        [
            ("content.opf", epub2_opf(items, spine)),
            ("toc.ncx", ncx),
            ("one.html", one),
            ("notes.html", notes),
            ("broken.html", broken),
            ("two.html", two),
        ],
        "content.opf",
    )


def epub_encrypted(encrypted: str, font: bool) -> bytes:
    xhtml = "application/xhtml+xml"
    items = f'<item id="c" href="c.xhtml" media-type="{xhtml}"/>'
    if font:
        items += '<item id="f" href="fonts/f.otf" media-type="font/otf"/>'
    files: list[tuple[str, bytes | str]] = [
        ("content.opf", epub2_opf(items, '<itemref idref="c"/>', "Locked")),
        ("c.xhtml", epub_xhtml("<p>Text.</p>")),
        (
            "META-INF/encryption.xml",
            '<?xml version="1.0"?>'
            '<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" '
            'xmlns:enc="http://www.w3.org/2001/04/xmlenc#">'
            '<enc:EncryptedData><enc:EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/>'
            f'<enc:CipherData><enc:CipherReference URI="{encrypted}"/></enc:CipherData>'
            "</enc:EncryptedData></encryption>",
        ),
    ]
    if font:
        files.append(("fonts/f.otf", b"OTTO\x00\x01\x02\x03"))
    return epub_zip(files, "content.opf")


def garden_diary_md(garden: str) -> str:
    """`garden` with a diary that repeats none of its phrases."""
    entries = (
        f"Day {day}. Entry {7 * day + 3} says that it was dry, and that row "
        f"{3 * day + 1} was hoed twice before noon. The barrow went to the heap "
        f"{day % 9 + 2} times, and nobody counted the worms."
        for day in range(1, 101)
    )
    return "\n\n".join([garden.rstrip(), "## The diary", *entries]) + "\n"


def images_md() -> str:
    """Markdown showing the pictures in pics/ in every way there is."""
    return """# Pictures

Before the figure.

![A plate](pics/plate%20one.png)

A ![small dot](pics/dot.png) dot in the text.

[![A linked plate](<pics/plate one.png>)](https://example.org/)

![A plate by reference][plate]

![A missing one](pics/missing.png)

![One on the web](https://example.org/a.png)

| Cell |
|------|
| ![In a cell](pics/dot.png) |

The end.

[plate]: pics/plate%20one.png
"""


def plate_png() -> bytes:
    """40x20 px, the left half blue and the right half red."""
    row = b"\0" + bytes((0, 0, 200)) * 20 + bytes((200, 0, 0)) * 20
    return (
        b"\x89PNG\r\n\x1a\n"
        + comic_png_chunk(b"IHDR", struct.pack(">IIBBBBB", 40, 20, 8, 2, 0, 0, 0))
        + comic_png_chunk(b"IDAT", zlib.compress(row * 20))
        + comic_png_chunk(b"IEND", b"")
    )


def sample_md() -> str:
    """Markdown using every construct the block tree knows."""
    lines = [
        "---",
        "title: Sample",
        "---",
        "",
        "# Café *naïve* heading",
        "",
        "Setext heading",
        "==============",
        "",
        'Plain **strong** and ~~struck~~ text, a `code span`, a [link](http://example.org "Title"),',
        'an image ![alt text](pic.png), an escaped \\*star\\*, an entity &amp; "quotes" -- a dash.',
        "A hard break  ",  # two trailing spaces
        "and another\\",
        "line.<br> A footnote[^note].",
        "",
        "- [x] done",
        "- [ ] todo",
        "",
        "3. three",
        "4. four",
        "",
        "> Quoted",
        "> > nested",
        "",
        "```rust",
        "fn main() {}",
        "```",
        "",
        "    indented code",
        "",
        "| Left | Centre |",
        "|:-----|:------:|",
        "| a    | b      |",
        "",
        "***",
        "",
        "<div>html</div>",
        "",
        "[ref]: http://example.org",
        "",
        "[^note]: The note.",
    ]
    return "\n".join(lines) + "\n"


def tables_md() -> str:
    """Markdown tables to look at: numbers, wrapped words, and one too
    wide for the page, set sideways."""
    return """# Tables

The great rivers differ less in length than in the water they carry. The figures below are those most often quoted; the lengths especially depend on where a source is judged to begin.

| River | Continent | Length (km) |
|---|---|---|
| Nile | Africa | 6 650 |
| Amazon | South America | 6 400 |
| Yangtze | Asia | 6 300 |
| Mississippi | North America | 6 275 |
| Yenisei | Asia | 5 539 |
| Danube | Europe | 2 850 |

The Amazon alone carries about a fifth of all the fresh water that reaches the sea, more than the next seven rivers together.

| River | Continent | Length (km) | Flow (m³/s) |
|---|---|---|---|
| Nile | Africa | 6 650 | 2 800 |
| Amazon | South America | 6 400 | 209 000 |
| Yangtze | Asia | 6 300 | 30 166 |
| Mississippi | North America | 6 275 | 16 792 |

A wordier table follows, whose cells must wrap.

| Term | Meaning |
|---|---|
| Kerning | The adjustment of space between particular pairs of letters, so that the gaps look even to the eye. |
| Leading | The distance from one baseline to the next, named after the strips of lead once set between lines of type. |
| Measure | The width of a column of text, best kept between forty-five and seventy-five characters. |

The table below has too many columns for this small page, so it is set on a page of its own, turned a quarter.

| Country | Capital | Population | Area (km²) | Density | GDP (bn $) | Language | Currency | Calling code |
|---|---|---|---|---|---|---|---|---|
| Sweden | Stockholm | 10 540 000 | 450 295 | 23.4 | 593.3 | Swedish | Krona | +46 |
| Norway | Oslo | 5 550 000 | 385 207 | 14.4 | 485.5 | Norwegian | Krone | +47 |
| Denmark | Copenhagen | 5 950 000 | 42 933 | 138.6 | 404.2 | Danish | Krone | +45 |
| Finland | Helsinki | 5 600 000 | 338 455 | 16.5 | 300.2 | Finnish | Euro | +358 |
| Iceland | Reykjavík | 390 000 | 103 000 | 3.8 | 31.0 | Icelandic | Króna | +354 |

The text goes on after the table, on the page after it.
"""


if __name__ == "__main__":
    here = Path(__file__).resolve().parent
    (here / "not-a-pdf.txt").write_bytes(not_a_pdf())
    (here / "truncated.pdf").write_bytes(truncated_pdf())
    (here / "encrypted.pdf").write_bytes(password_pdf())
    (here / "encrypted-pubkey.pdf").write_bytes(pubkey_pdf())
    (here / "encrypted-damaged.pdf").write_bytes(damaged_encryption_pdf())
    garden = (here / "garden.md").read_bytes().decode()
    (here / "garden-diary.md").write_bytes(garden_diary_md(garden).encode())
    (here / "sample.md").write_bytes(sample_md().encode())
    (here / "tables.md").write_bytes(tables_md().encode())
    (here / "images.md").write_bytes(images_md().encode())
    (here / "pics").mkdir(exist_ok=True)
    (here / "pics" / "plate one.png").write_bytes(plate_png())
    (here / "pics" / "dot.png").write_bytes(comic_png(8, 8, (0, 0, 0)))
    (here / "outline.pdf").write_bytes(outline())
    (here / "outline-empty.pdf").write_bytes(outline_empty())
    (here / "outline-deep.pdf").write_bytes(outline_deep())
    (here / "page-labels.pdf").write_bytes(page_labels())
    (here / "two-pages.pdf").write_bytes(two_pages())
    (here / "zero-pages.pdf").write_bytes(zero_pages())
    (here / "text.pdf").write_bytes(text())
    (here / "render-modes.pdf").write_bytes(render_modes())
    (here / "tj.pdf").write_bytes(tj())
    (here / "links.pdf").write_bytes(links())
    (here / "page-buttons.pdf").write_bytes(page_buttons())
    (here / "cropped-links.pdf").write_bytes(cropped_links())
    (here / "properties.pdf").write_bytes(properties())
    (here / "black.pdf").write_bytes(black())
    (here / "mixed-sizes.pdf").write_bytes(mixed_sizes())
    (here / "tiling.pdf").write_bytes(tiling())
    (here / "type3.pdf").write_bytes(type3())
    (here / "shared-names.pdf").write_bytes(shared_names())
    (here / "comic.cbz").write_bytes(comic())
    (here / "comic-deflated.cbz").write_bytes(comic(zipfile.ZIP_DEFLATED))
    (here / "comic-alpha.cbz").write_bytes(comic_alpha())
    (here / "comic-oriented.cbz").write_bytes(comic_oriented())
    (here / "comic-broken.cbz").write_bytes(comic_broken())
    (here / "comic-damaged.cbz").write_bytes(comic_damaged())
    (here / "comic-duplicate.cbz").write_bytes(comic_duplicate())
    (here / "comic-empty.cbz").write_bytes(comic_empty())
    (here / "comic-huge.cbz").write_bytes(comic_huge())
    (here / "comic-bad-info.cbz").write_bytes(comic_bad_info())
    (here / "book.epub").write_bytes(epub_book())
    (here / "images.epub").write_bytes(epub_images())
    (here / "styled.epub").write_bytes(epub_styled())
    (here / "book2.epub").write_bytes(epub_book2())
    (here / "drm.epub").write_bytes(epub_encrypted("c.xhtml", False))
    (here / "obfuscated.epub").write_bytes(epub_encrypted("fonts/f.otf", True))
