# TeX font names: review minors (issue #164)

Date: 2026-11-29. Agreed with the user. Follows
`2026-10-26-tex-font-names-design.md`.

## The changes

1. **"Slanted" counts as slanted.** `CMSL` (Slanted), `CMBXSL` (Bold
   Extended Slanted) and `CMSLTT` (Slanted Typewriter) sorted among the
   upright styles. The order is now lighter first, upright before
   slanted, the plain style (`Roman` or `Regular`) before its
   weight-mates, then by name: `(weight, slanted, !plain, name)`.
2. **Roman and Regular lead their weight.** `CMCSC` and `CMMI` used to
   come before `CMR`, because equal weights sort by name.
3. **`CMINCH` is the one name without a design size that matches.** TeX
   loads `cminch` with no size, so `CMINCH` is the only name a PDF can
   carry for it. It has a table of its own, `TEX_FONTS_WITHOUT_SIZE`,
   and the rule for the rest is unchanged: an abbreviation with no size
   (`CMR`) still reads as it is.
4. **More of the classic fonts are named.** The Computer Modern ones
   keep the family their AFMs carry; the symbol fonts get a family of
   our own, since their AFMs say only "LaTeX" or the file name:

   | names | family | styles |
   | --- | --- | --- |
   | `LASY`/`LASYB` | LaTeX Symbols | Regular, Bold |
   | `LCIRCLE`/`LCIRCLEW` | LaTeX Circles | Regular, Bold |
   | `LINE`/`LINEW` | LaTeX Lines | Regular, Bold |
   | `RSFS` | Ralph Smith's Formal Script | Regular |
   | `STMARY` | St Mary's Road | Regular |
   | `WASY`/`WASYB`/`WASYSL` | Waldi Symbols | Regular, Bold, Slanted |
   | `CMEXB` | Computer Modern | Math Bold Extension |
   | `SFSO` | Computer Modern | Sans Serif Bold Extended Slanted |

   The `w` shapes are "Bold": their AFMs say `Weight Bold`, LaTeX uses
   them for `\thicklines`, and "Wide" would read as an expanded face.
   `SFSO` is the cm-super shape `so`, "Computer Modern Sans Serif Bold
   Extended Slanted" in the package's README and AFM.
5. **Euler Extension.** `EUEX` is family "Euler Extension", style
   "Regular", like the Euler Fraktur, Roman and Script fonts beside it.
6. **TeX names are read without case.** Old dvips bitmap output names
   them in lowercase (`cmr10`), and that now reads as Computer Modern
   Roman too.

## Not done

`EC`/`TC` names (`ecrm1000`), the other CM-Super shapes (`sfsc`, `sfoc`,
`sfci`, …), and the SliTeX one-sized shapes stay raw: not in #164, and a
table change of their own.
