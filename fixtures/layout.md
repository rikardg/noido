# Paragraphs

<!-- fill 20 -->

The compositor set each line by hand, letter by letter, and justified it with thin spaces until it was tight in the stick. Hyphenation was a last resort, although extraordinarily long words such as internationalisation or counterrevolutionary left little choice. A page was made up from the galleys afterwards; the maker-up kept the first and the last line of a paragraph from standing alone. Where that could not be done, a word was added or taken out somewhere above, which nobody noticed.

A paragraph of its own, *in italics here*, **bold here** and ~~struck~~ there. The compositor set each line by hand, letter by letter, and justified it with thin spaces until it was tight in the stick. Hyphenation was a last resort, although extraordinarily long words such as internationalisation or counterrevolutionary left little choice. 

# Widows

<!-- fill 26 -->

one\
two\
three

# Orphans

<!-- fill 25 -->

one\
two\
three\
four

# Headings of a length that takes more than one line to set

## The second level

### The third level

#### The fourth level

##### The fifth level

###### The sixth level

A page was made up from the galleys afterwards; the maker-up kept the first and the last line of a paragraph from standing alone. Where that could not be done, a word was added or taken out somewhere above, which nobody noticed.

<!-- fill 10 -->

## A heading that would be alone

A page was made up from the galleys afterwards; the maker-up kept the first and the last line of a paragraph from standing alone. Where that could not be done, a word was added or taken out somewhere above, which nobody noticed.

# Lists

<!-- fill 18 -->

- The compositor set each line by hand, letter by letter, and justified it with thin spaces until it was tight in the stick. Hyphenation was a last resort, although extraordinarily long words such as internationalisation or counterrevolutionary left little choice. 
- Short.
  1. One, numbered.
  2. A page was made up from the galleys afterwards; the maker-up kept the first and the last line of a paragraph from standing alone. Where that could not be done, a word was added or taken out somewhere above, which nobody noticed.
     - Third level.

     A second paragraph of the item.
- [ ] To do.
- [x] Done.

A page was made up from the galleys afterwards; the maker-up kept the first and the last line of a paragraph from standing alone. Where that could not be done, a word was added or taken out somewhere above, which nobody noticed.

9. Nine.
10. Ten.

# Quotes

<!-- fill 21 -->

> The compositor set each line by hand, letter by letter, and justified it with thin spaces until it was tight in the stick. Hyphenation was a last resort, although extraordinarily long words such as internationalisation or counterrevolutionary left little choice. 
>
> > A quote in it. A page was made up from the galleys afterwards; the maker-up kept the first and the last line of a paragraph from standing alone. Where that could not be done, a word was added or taken out somewhere above, which nobody noticed.
>
> - A list in it.

# Code

Inline `code_in_text(1)` and a longer `crates/noido-typeset/src/lines.rs::break_paragraph`, over a line's end.

<!-- fill 19 -->

```rust
fn main() {
    let long = "a line that is a good deal longer than the measure of either page, so it is broken";
    for i in 0..3 {

        println!("{i}");
    }
}

// Over the page.
fn one() {}
fn two() {}
```

# Tables

<!-- fill 16 -->

| Wood | Used for | Growth | Weight |
|:-----|:--------:|--------|-------:|
| Oak | timber | slow | 720 |
| Ash | handles | quick | 680 |
| Elm | coffins | quick | 560 |
| Lime | carving | quick | 530 |
| Beech | type | slow | 710 |
| Pear | blocks | slow | 700 |
| Box | engraving | very slow | 950 |
| Holly | inlay | slow | 750 |
| Maple | rollers | slow | 640 |
| Pine | cases | quick | 500 |

A page was made up from the galleys afterwards; the maker-up kept the first and the last line of a paragraph from standing alone. Where that could not be done, a word was added or taken out somewhere above, which nobody noticed.

# Wide tables

Before the table.

| Foundry | Town | Founded | Closed | Typefaces sold | Still known for | Moved to | Remarks |
|---|---|---|---|---|---|---|---|
| Caslon | London | 1720 | 1937 | 212 | Caslon Old Face | Sheffield | by royal appointment |
| Enschedé | Haarlem | 1743 | 1990 | 530 | Fleischman | Haarlem | kept its museum |
| Berling | Lund | 1837 | 1980 | 96 | Berling Antikva | Malmö | printers as well |
| Stempel | Frankfurt | 1895 | 1985 | 417 | Palatino | Darmstadt | part of Linotype |
| Caslon | London | 1720 | 1937 | 212 | Caslon Old Face | Sheffield | by royal appointment |
| Enschedé | Haarlem | 1743 | 1990 | 530 | Fleischman | Haarlem | kept its museum |
| Berling | Lund | 1837 | 1980 | 96 | Berling Antikva | Malmö | printers as well |
| Stempel | Frankfurt | 1895 | 1985 | 417 | Palatino | Darmstadt | part of Linotype |
| Caslon | London | 1720 | 1937 | 212 | Caslon Old Face | Sheffield | by royal appointment |
| Enschedé | Haarlem | 1743 | 1990 | 530 | Fleischman | Haarlem | kept its museum |
| Berling | Lund | 1837 | 1980 | 96 | Berling Antikva | Malmö | printers as well |
| Stempel | Frankfurt | 1895 | 1985 | 417 | Palatino | Darmstadt | part of Linotype |
| Caslon | London | 1720 | 1937 | 212 | Caslon Old Face | Sheffield | by royal appointment |
| Enschedé | Haarlem | 1743 | 1990 | 530 | Fleischman | Haarlem | kept its museum |
| Berling | Lund | 1837 | 1980 | 96 | Berling Antikva | Malmö | printers as well |
| Stempel | Frankfurt | 1895 | 1985 | 417 | Palatino | Darmstadt | part of Linotype |

After the table.

# Images

A ![small dot](pics/dot.png) dot in the text.

<!-- fill 23 -->

![A plate](<pics/plate one.png>)

![A missing one](pics/missing.png)

A page was made up from the galleys afterwards; the maker-up kept the first and the last line of a paragraph from standing alone. Where that could not be done, a word was added or taken out somewhere above, which nobody noticed.

# Footnotes

A note[^long] and another.[^short] The first again.[^long]

<!-- fill 21 -->

[^long]: The compositor set each line by hand, letter by letter, and justified it with thin spaces until it was tight in the stick. Hyphenation was a last resort, although extraordinarily long words such as internationalisation or counterrevolutionary left little choice. 

    A page was made up from the galleys afterwards; the maker-up kept the first and the last line of a paragraph from standing alone. Where that could not be done, a word was added or taken out somewhere above, which nobody noticed.

[^short]: Short.

# Links

A [link](https://example.org/), <https://example.org/a/rather/long/address/that/has/to/be/broken/somewhere/in/it.html> and one [to the paragraphs](#paragraphs).

---

After a rule.

# Right to left

<!-- fill 20 -->

המדפיס סידר כל שורה ביד, אות אחר אות, עד שהיתה ישרה. המדפיס סידר כל שורה ביד, אות אחר אות, עד שהיתה ישרה. המדפיס סידר כל שורה ביד, אות אחר אות, עד שהיתה ישרה. המדפיס סידר כל שורה ביד, אות אחר אות, עד שהיתה ישרה. המדפיס סידר כל שורה ביד, אות אחר אות, עד שהיתה ישרה. המדפיס סידר כל שורה ביד, אות אחר אות, עד שהיתה ישרה. המדפיס סידר כל שורה ביד, אות אחר אות, עד שהיתה ישרה.

كان الطابع يصف كل سطر بيده حرفا بعد حرف حتى يستقيم. كان الطابع يصف كل سطر بيده حرفا بعد حرف حتى يستقيم. كان الطابع يصف كل سطر بيده حرفا بعد حرف حتى يستقيم. كان الطابع يصف كل سطر بيده حرفا بعد حرف حتى يستقيم. كان الطابع يصف كل سطر بيده حرفا بعد حرف حتى يستقيم. كان الطابع يصف كل سطر بيده حرفا بعد حرف حتى يستقيم. كان الطابع يصف كل سطر بيده حرفا بعد حرف حتى يستقيم.

A line in English with שלום עולם in it, and 123 after مرحبا.

- פריט ראשון
- פריט שני
