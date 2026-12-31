//! The CSS of a book, read for what it means: emphasis, alignment,
//! indents, breaks and what is hidden. The rest is skipped, and so is
//! what can't be read. Pure: no I/O.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, Token,
};
use roxmltree::Node;

/// What a chapter's rules say of an element. None: nothing, or that it is
/// as its parent. Lengths are in ems.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Declared {
    pub italic: Option<bool>,
    pub bold: Option<bool>,
    pub small_caps: Option<bool>,
    pub uppercase: Option<bool>,
    pub script: Option<Script>,
    pub align: Option<Side>,
    /// Of the first line; negative when it hangs.
    pub indent: Option<f32>,
    /// Above, below, left.
    pub margin: [Option<f32>; 3],
    pub padding_left: Option<f32>,
    /// Whether a list's items have markers.
    pub markers: Option<bool>,
    pub hidden: Option<bool>,
    pub break_before: Option<bool>,
    pub break_after: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    Super,
    Sub,
}

/// Where the lines of a block go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    /// As the house sets text.
    #[default]
    Start,
    Center,
    Right,
}

/// How much work finding a book's rules may take before its sheets are left
/// alone: about one for each part of a selector held against an element.
/// Real books take a small part of it; a book made to take forever is what
/// it stops.
pub const MOST_WORK: usize = 100_000_000;

/// A percentage is taken of a measure this wide: the sides of the page are
/// noido's, not the book's.
const MEASURE_EM: f32 = 25.0;

/// No length a book means is longer.
const LONGEST_EM: f32 = 1000.0;

#[cfg(test)]
thread_local! {
    /// How many times an element was tried against a rule.
    static TRIES: Cell<usize> = const { Cell::new(0) };
    /// How many sheets, classes, parts of selectors and nodes were looked at
    /// for it.
    static LOOKED: Cell<usize> = const { Cell::new(0) };
}

/// A stylesheet: its rules that say something noido reads.
#[derive(Debug, Default)]
pub struct Sheet {
    /// In the order of the sheet.
    rules: Vec<Rule>,
    /// Which of the rules may match an element, by the last part of their
    /// selector: its id, else its first class, else its tag.
    by_id: HashMap<String, Vec<usize>>,
    by_class: HashMap<String, Vec<usize>>,
    by_tag: HashMap<String, Vec<usize>>,
    by_none: Vec<usize>,
}

#[derive(Debug)]
struct Rule {
    selector: Selector,
    /// Shared by the selectors of a group.
    says: Arc<[Say]>,
}

/// A declaration, read.
#[derive(Clone, Copy, Debug)]
struct Say {
    important: bool,
    what: What,
}

/// One value set; None takes back what was said before.
#[derive(Clone, Copy, Debug)]
enum What {
    Italic(Option<bool>),
    Bold(Option<bool>),
    SmallCaps(Option<bool>),
    Uppercase(Option<bool>),
    Script(Option<Script>),
    Align(Option<Side>),
    Indent(Option<f32>),
    /// Which of [`Declared::margin`].
    Margin(usize, Option<f32>),
    PaddingLeft(Option<f32>),
    Markers(Option<bool>),
    Hidden(Option<bool>),
    BreakBefore(Option<bool>),
    BreakAfter(Option<bool>),
}

impl Declared {
    fn set(&mut self, what: What) {
        match what {
            What::Italic(v) => self.italic = v,
            What::Bold(v) => self.bold = v,
            What::SmallCaps(v) => self.small_caps = v,
            What::Uppercase(v) => self.uppercase = v,
            What::Script(v) => self.script = v,
            What::Align(v) => self.align = v,
            What::Indent(v) => self.indent = v,
            What::Margin(side, v) => self.margin[side] = v,
            What::PaddingLeft(v) => self.padding_left = v,
            What::Markers(v) => self.markers = v,
            What::Hidden(v) => self.hidden = v,
            What::BreakBefore(v) => self.break_before = v,
            What::BreakAfter(v) => self.break_after = v,
        }
    }
}

impl Sheet {
    /// Never fails: what can't be read is skipped.
    pub fn parse(css: &str) -> Sheet {
        let mut sheet = Sheet::default();
        let mut input = Parser::new(css);
        for (selectors, says) in StyleSheetParser::new(&mut input, &mut Rulesets).flatten() {
            if says.is_empty() {
                continue;
            }
            let says: Arc<[Say]> = says.into();
            for selector in selectors {
                sheet.add(Rule {
                    selector,
                    says: says.clone(),
                });
            }
        }
        sheet
    }

    fn add(&mut self, rule: Rule) {
        let last = &rule.selector.last;
        let list = if let Some(id) = last.ids.first() {
            self.by_id.entry(id.clone()).or_default()
        } else if let Some(class) = last.classes.first() {
            self.by_class.entry(class.clone()).or_default()
        } else if let Some(tag) = &last.tag {
            self.by_tag.entry(tag.clone()).or_default()
        } else {
            &mut self.by_none
        };
        list.push(self.rules.len());
        self.rules.push(rule);
    }

    /// The rules that may match an element of this id, these classes and
    /// this tag, in no order.
    fn candidates<'a>(
        &'a self,
        id: Option<&'a str>,
        classes: &'a [&'a str],
        tag: &'a str,
    ) -> impl Iterator<Item = usize> + 'a {
        let ids = id.and_then(|id| self.by_id.get(id));
        let classes = classes.iter().filter_map(|c| self.by_class.get(*c));
        let tags = self.by_tag.get(tag);
        (ids.into_iter().chain(classes).chain(tags))
            .chain([&self.by_none])
            .flatten()
            .copied()
    }
}

/// The rules of a chapter: its sheets, in the order it names them.
pub struct Rules {
    sheets: Vec<Arc<Sheet>>,
    /// The work left of [`MOST_WORK`].
    left: Cell<usize>,
}

impl Rules {
    pub fn new(sheets: Vec<Arc<Sheet>>) -> Rules {
        Rules::with_work(sheets, MOST_WORK)
    }

    /// Rules that do no more than this much `work`.
    pub fn with_work(sheets: Vec<Arc<Sheet>>, work: usize) -> Rules {
        // Of a sheet named more than once, the last counts.
        let mut seen = HashSet::new();
        let mut sheets: Vec<_> = (sheets.into_iter().rev())
            .filter(|sheet| !sheet.rules.is_empty() && seen.insert(Arc::as_ptr(sheet)))
            .collect();
        sheets.reverse();
        Rules {
            sheets,
            left: Cell::new(work),
        }
    }

    /// Takes `work` of what is left; false once it is used up.
    fn spend(&self, work: usize) -> bool {
        let left = self.left.get().checked_sub(work);
        self.left.set(left.unwrap_or(0));
        left.is_some()
    }

    /// How much of the work is left.
    pub fn work_left(&self) -> usize {
        self.left.get()
    }

    /// What the sheets and its own `style` say of an element.
    pub fn of(&self, node: Node) -> Declared {
        let mut classes: Vec<&str> = node
            .attribute("class")
            .map(|c| c.split_ascii_whitespace().collect())
            .unwrap_or_default();
        classes.sort_unstable();
        classes.dedup();
        let tag = node.tag_name().name().to_ascii_lowercase();
        // The rules that match, the weaker first.
        let mut matched: Vec<([u8; 3], usize, usize)> = Vec::new();
        for (s, sheet) in self.sheets.iter().enumerate() {
            looked_at();
            if !self.spend(1 + classes.len()) {
                break;
            }
            for r in sheet.candidates(node.attribute("id"), &classes, &tag) {
                #[cfg(test)]
                TRIES.set(TRIES.get() + 1);
                let Rule { selector, says } = &sheet.rules[r];
                if selector.matches(node, &classes, self) && self.spend(says.len()) {
                    matched.push((selector.specificity, s, r));
                }
                if self.left.get() == 0 {
                    break;
                }
            }
        }
        if self.left.get() == 0 {
            matched.clear();
        }
        matched.sort_unstable();
        let own = node.attribute("style").map(declarations);
        let mut declared = Declared::default();
        for important in [false, true] {
            let sheets = matched
                .iter()
                .flat_map(|&(_, s, r)| self.sheets[s].rules[r].says.iter());
            for say in sheets.chain(own.iter().flatten()) {
                if say.important == important {
                    declared.set(say.what);
                }
            }
        }
        declared
    }
}

fn looked_at() {
    #[cfg(test)]
    LOOKED.set(LOOKED.get() + 1);
}

/// `a > b + c d`, read from its end.
#[derive(Debug, Default)]
struct Selector {
    /// What the element itself is.
    last: Compound,
    /// What stands before it, the nearest first, each with how it relates to
    /// the one after it.
    before: Vec<(Relation, Compound)>,
    /// Ids, classes and attributes, tags.
    specificity: [u8; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Relation {
    /// A blank: somewhere in it.
    Within,
    /// `>`: directly in it.
    Child,
    /// `+`: right after it.
    After,
}

/// `p#id.class[attribute]`.
#[derive(Debug, Default)]
struct Compound {
    /// In lower case; None for `*`.
    tag: Option<String>,
    ids: Vec<String>,
    classes: Vec<String>,
    attributes: Vec<Attribute>,
}

#[derive(Debug)]
struct Attribute {
    name: String,
    test: Test,
}

#[derive(Debug)]
enum Test {
    Is(String),
    HasWord(String),
    StartsWith(String),
    EndsWith(String),
    Contains(String),
    /// `|=`: this, or this and a hyphen.
    Language(String),
    Exists,
}

impl Test {
    fn holds(&self, value: &str) -> bool {
        match self {
            Test::Is(v) => value == v,
            Test::HasWord(v) => value.split_ascii_whitespace().any(|w| w == v),
            Test::StartsWith(v) => !v.is_empty() && value.starts_with(v.as_str()),
            Test::EndsWith(v) => !v.is_empty() && value.ends_with(v.as_str()),
            Test::Contains(v) => !v.is_empty() && value.contains(v.as_str()),
            Test::Language(v) => value
                .strip_prefix(v.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-')),
            Test::Exists => true,
        }
    }
}

impl Compound {
    fn has_tag_of(&self, node: Node) -> bool {
        let name = node.tag_name().name();
        self.tag
            .as_ref()
            .is_none_or(|t| name.eq_ignore_ascii_case(t))
    }

    /// About how much work [`Self::matches`] is.
    fn work(&self, node: Node) -> usize {
        if !self.has_tag_of(node) {
            return 1;
        }
        if self.ids.is_empty() && self.classes.is_empty() && self.attributes.is_empty() {
            return 1;
        }
        let parts = self.ids.len() + self.classes.len() + self.attributes.len();
        let letters: usize = node.attributes().map(|a| a.value().len()).sum();
        parts * (1 + node.attributes().len() + letters / 8)
    }

    /// `classes`: the element's, if they have been read already.
    fn matches(&self, node: Node, classes: Option<&[&str]>) -> bool {
        let has_class = |class: &String| match classes {
            Some(classes) => classes.contains(&class.as_str()),
            None => node.attribute("class").is_some_and(|c| {
                (c.split_ascii_whitespace())
                    .inspect(|_| looked_at())
                    .any(|c| c == class)
            }),
        };
        looked_at();
        self.has_tag_of(node)
            && (self.ids.iter()).all(|id| node.attribute("id") == Some(id.as_str()))
            && self.classes.iter().all(has_class)
            && self.attributes.iter().all(|a| {
                // Whatever its prefix: `epub|type` is `epub:type`.
                node.attributes()
                    .any(|it| it.name() == a.name && a.test.holds(it.value()))
            })
    }
}

fn parent<'a, 'i>(node: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    node.parent().filter(Node::is_element)
}

impl Selector {
    fn matches(&self, node: Node, classes: &[&str], rules: &Rules) -> bool {
        if !(rules.spend(self.last.work(node)) && self.last.matches(node, Some(classes))) {
            return false;
        }
        // Parts joined by `>` and `+` stand together. The nearest place
        // around the element where they do leaves the most elements to
        // look for the rest in, so no other needs to be tried.
        let mut at = node;
        let mut rest = self.before.as_slice();
        while let Some((relation, _)) = rest.first() {
            let within = *relation == Relation::Within;
            let together = 1 + rest[1..]
                .iter()
                .take_while(|(r, _)| *r != Relation::Within)
                .count();
            let (part, after) = rest.split_at(together);
            let found = if within {
                let around = std::iter::successors(parent(at), |n| parent(*n));
                around
                    .take_while(|n| rules.spend(part[0].1.work(*n)))
                    .filter(|n| part[0].1.matches(*n, None))
                    .find_map(|n| stands(&part[1..], n, rules))
            } else {
                stands(part, at, rules)
            };
            let Some(found) = found else {
                return false;
            };
            at = found;
            rest = after;
        }
        true
    }
}

/// The first element of `part`, whose parts are joined by `>` and `+`, if
/// it stands right before `at`.
fn stands<'a, 'i>(
    part: &[(Relation, Compound)],
    at: Node<'a, 'i>,
    rules: &Rules,
) -> Option<Node<'a, 'i>> {
    part.iter().try_fold(at, |at, (relation, compound)| {
        let next = match relation {
            // Past the text and comments between them.
            Relation::After => std::iter::successors(at.prev_sibling(), Node::prev_sibling)
                .take_while(|_| rules.spend(1))
                .find(Node::is_element),
            _ => parent(at),
        };
        next.filter(|n| rules.spend(compound.work(*n)) && compound.matches(*n, None))
    })
}

type Failed = ParseError<()>;

fn unread<T>() -> Result<T, Failed> {
    Err(ParseError::custom(()))
}

/// Reads a sheet's rules into their selectors and declarations.
struct Rulesets;

impl<'i> QualifiedRuleParser<'i> for Rulesets {
    type Prelude = Vec<Selector>;
    type QualifiedRule = (Vec<Selector>, Vec<Say>);
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Vec<Selector>, Failed> {
        // One that can't be read doesn't take the group with it, as it
        // would in a browser: most are for what noido doesn't draw.
        Ok(input.parse_comma_separated_ignoring_errors(selector))
    }

    fn parse_block(
        &mut self,
        selectors: Vec<Selector>,
        _: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::QualifiedRule, Failed> {
        Ok((selectors, block(input)))
    }
}

/// Every at-rule is skipped, with its block.
impl AtRuleParser<'_> for Rulesets {
    type Prelude = ();
    type AtRule = (Vec<Selector>, Vec<Say>);
    type Error = ();
}

fn selector(input: &mut Parser) -> Result<Selector, Failed> {
    let mut parts = vec![(Relation::Within, Compound::default())];
    let mut empty = true;
    let mut specificity = [0u8; 3];
    let mut count = |n: usize| specificity[n] = specificity[n].saturating_add(1);
    // What joins the next part to the ones before it, if it is past one.
    let mut joined: Option<Relation> = None;
    input.skip_whitespace();
    while let Ok(token) = input.next_including_whitespace() {
        let token = token.clone();
        let relation = match token {
            Token::WhiteSpace(_) => Some(Relation::Within),
            Token::Delim('>') => Some(Relation::Child),
            Token::Delim('+') => Some(Relation::After),
            _ => None,
        };
        if let Some(relation) = relation {
            joined = match (joined, relation) {
                _ if empty => return unread(),
                (None | Some(Relation::Within), relation) => Some(relation),
                (joined, Relation::Within) => joined,
                _ => return unread(),
            };
            continue;
        }
        if let Some(relation) = joined.take() {
            parts.push((relation, Compound::default()));
            empty = true;
        }
        let first = std::mem::replace(&mut empty, false);
        let part = &mut parts.last_mut().expect("there is one from the start").1;
        match token {
            Token::Ident(tag) if first => {
                part.tag = Some(tag.to_ascii_lowercase());
                count(2);
            }
            Token::Delim('*') if first => {}
            Token::IDHash(id) => {
                part.ids.push(id.to_string());
                count(0);
            }
            Token::Delim('.') => match input.next_including_whitespace() {
                Ok(Token::Ident(class)) => {
                    part.classes.push(class.to_string());
                    count(1);
                }
                _ => return unread(),
            },
            Token::SquareBracketBlock => {
                part.attributes.push(input.parse_nested_block(attribute)?);
                count(1);
            }
            _ => return unread(),
        }
    }
    // A blank at the end joins nothing.
    if empty || !matches!(joined, None | Some(Relation::Within)) {
        return unread();
    }
    // Each part has how it is joined to the one before it; from the end,
    // that is how the one before it is joined to it.
    let mut before = Vec::with_capacity(parts.len() - 1);
    let (mut relation, last) = parts.pop().expect("there is one from the start");
    while let Some((next, compound)) = parts.pop() {
        before.push((relation, compound));
        relation = next;
    }
    Ok(Selector {
        last,
        before,
        specificity,
    })
}

fn attribute(input: &mut Parser) -> Result<Attribute, Failed> {
    let mut name = input.expect_ident()?.to_string();
    // `epub|type`: a prefix, then the name.
    let prefixed = |input: &mut Parser| -> Result<String, Failed> {
        input.expect_delim('|')?;
        Ok(input.expect_ident()?.to_string())
    };
    if let Ok(after) = input.try_parse(prefixed) {
        name = after;
    }
    let make: fn(String) -> Test = match input.next() {
        Err(_) => {
            return Ok(Attribute {
                name,
                test: Test::Exists,
            });
        }
        Ok(Token::Delim('=')) => Test::Is,
        Ok(Token::IncludeMatch) => Test::HasWord,
        Ok(Token::DashMatch) => Test::Language,
        Ok(Token::PrefixMatch) => Test::StartsWith,
        Ok(Token::SuffixMatch) => Test::EndsWith,
        Ok(Token::SubstringMatch) => Test::Contains,
        Ok(_) => return unread(),
    };
    let test = make(input.expect_ident_or_string()?.to_string());
    Ok(Attribute { name, test })
}

/// The declarations of a `style` attribute.
fn declarations(style: &str) -> Vec<Say> {
    block(&mut Parser::new(style))
}

/// The declarations of a rule, those that can be read.
fn block(input: &mut Parser) -> Vec<Say> {
    let mut reader = Declarations(Vec::new());
    RuleBodyParser::new(input, &mut reader).for_each(drop);
    reader.0
}

struct Declarations(Vec<Say>);

impl<'i> DeclarationParser<'i> for Declarations {
    type Declaration = ();
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _: &ParserState,
    ) -> Result<(), Failed> {
        let mut words = Vec::new();
        let mut important = false;
        while let Ok(token) = input.next() {
            match token {
                Token::Delim('!') => {
                    input.expect_ident_matching("important")?;
                    input.expect_exhausted()?;
                    important = true;
                }
                token => words.push(Word::of(token)),
            }
        }
        let says = read(&name.to_ascii_lowercase(), &words);
        self.0
            .extend(says.into_iter().map(|what| Say { important, what }));
        Ok(())
    }
}

impl AtRuleParser<'_> for Declarations {
    type Prelude = ();
    type AtRule = ();
    type Error = ();
}

impl QualifiedRuleParser<'_> for Declarations {
    type Prelude = ();
    type QualifiedRule = ();
    type Error = ();
}

impl RuleBodyItemParser<'_, (), ()> for Declarations {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

/// A part of a value.
#[derive(Debug, PartialEq)]
enum Word {
    /// In lower case.
    Name(String),
    /// A number without a unit.
    Number(f32),
    /// In ems.
    Length(f32),
    /// A string, a function, a length in a unit that isn't read, a sign.
    Other,
}

impl Word {
    fn of(token: &Token) -> Word {
        let length = |em: f32| {
            if em.abs() <= LONGEST_EM {
                Word::Length(em)
            } else {
                Word::Other
            }
        };
        match token {
            Token::Ident(name) => Word::Name(name.to_ascii_lowercase()),
            Token::Number { value, .. } => Word::Number(*value),
            Token::Percentage { unit_value, .. } => length(unit_value * MEASURE_EM),
            Token::Dimension { value, unit, .. } => {
                match unit.to_ascii_lowercase().as_str() {
                    // Of whatever size the text is: it is set in one.
                    "em" | "rem" => length(*value),
                    "px" => length(value / 16.0),
                    "pt" => length(value / 12.0),
                    "pc" => length(*value),
                    "in" => length(value * 6.0),
                    "cm" => length(value * 6.0 / 2.54),
                    "mm" => length(value * 6.0 / 25.4),
                    // About half as large as the text, in most fonts.
                    "ex" | "ch" => length(value / 2.0),
                    _ => Word::Other,
                }
            }
            _ => Word::Other,
        }
    }

    fn name(&self) -> &str {
        match self {
            Word::Name(name) => name,
            _ => "",
        }
    }

    /// As a margin, or an indent.
    fn length(&self) -> Option<f32> {
        match self {
            Word::Length(em) => Some(*em),
            Word::Number(0.0) => Some(0.0),
            Word::Name(auto) if auto == "auto" => Some(0.0),
            _ => None,
        }
    }
}

/// What a declaration sets; nothing if it can't be read, or isn't.
fn read(name: &str, words: &[Word]) -> Vec<What> {
    let [first, ..] = words else {
        return Vec::new();
    };
    // Back to what the element is without the rules before.
    let back = matches!(first.name(), "inherit" | "initial" | "unset" | "revert");
    let one = |what: fn(Option<bool>) -> What, value: Option<bool>| {
        if back || value.is_some() {
            vec![what(value)]
        } else {
            Vec::new()
        }
    };
    let length = |what: &dyn Fn(Option<f32>) -> What| match first.length() {
        None if !back => Vec::new(),
        value => vec![what(value)],
    };
    let breaks = || match first.name() {
        "always" | "page" | "left" | "right" | "recto" | "verso" => Some(true),
        "auto" | "avoid" | "avoid-page" => Some(false),
        _ => None,
    };
    match name {
        "font-style" => one(What::Italic, slant(first)),
        "font-weight" => one(What::Bold, weight(first)),
        "font-variant" | "font-variant-caps" => one(What::SmallCaps, small_caps(words)),
        "font" => font(words, back),
        "text-transform" => one(
            What::Uppercase,
            match first.name() {
                "uppercase" => Some(true),
                "none" | "capitalize" | "lowercase" => Some(false),
                _ => None,
            },
        ),
        "vertical-align" => match first.name() {
            "super" => vec![What::Script(Some(Script::Super))],
            "sub" => vec![What::Script(Some(Script::Sub))],
            "" => Vec::new(),
            _ => vec![What::Script(None)],
        },
        "text-align" => match first.name() {
            "center" | "-webkit-center" => vec![What::Align(Some(Side::Center))],
            "right" | "end" => vec![What::Align(Some(Side::Right))],
            "left" | "start" | "justify" => vec![What::Align(Some(Side::Start))],
            _ if back => vec![What::Align(None)],
            _ => Vec::new(),
        },
        "text-indent" => length(&What::Indent),
        "margin-top" => length(&|v| What::Margin(0, v)),
        "margin-bottom" => length(&|v| What::Margin(1, v)),
        "margin-left" => length(&|v| What::Margin(2, v)),
        "padding-left" => length(&What::PaddingLeft),
        "margin" if back => (0..3).map(|side| What::Margin(side, None)).collect(),
        "margin" => match sides(words) {
            Some([top, _, bottom, left]) => vec![
                What::Margin(0, Some(top)),
                What::Margin(1, Some(bottom)),
                What::Margin(2, Some(left)),
            ],
            None => Vec::new(),
        },
        "padding" if back => vec![What::PaddingLeft(None)],
        "padding" => (sides(words).into_iter())
            .map(|[.., left]| What::PaddingLeft(Some(left)))
            .collect(),
        "list-style-type" | "list-style" => one(What::Markers, markers(words)),
        "display" => one(What::Hidden, (!back).then_some(first.name() == "none")),
        "page-break-before" | "break-before" => one(What::BreakBefore, breaks()),
        "page-break-after" | "break-after" => one(What::BreakAfter, breaks()),
        _ => Vec::new(),
    }
}

fn slant(word: &Word) -> Option<bool> {
    match word.name() {
        "italic" | "oblique" => Some(true),
        "normal" => Some(false),
        _ => None,
    }
}

fn weight(word: &Word) -> Option<bool> {
    match word {
        Word::Number(weight) => Some(*weight >= 600.0),
        word => match word.name() {
            "bold" | "bolder" => Some(true),
            "normal" | "lighter" => Some(false),
            _ => None,
        },
    }
}

fn small_caps(words: &[Word]) -> Option<bool> {
    if words
        .iter()
        .any(|w| matches!(w.name(), "small-caps" | "all-small-caps"))
    {
        return Some(true);
    }
    matches!(words[0].name(), "normal" | "none").then_some(false)
}

/// `italic bold 1em/1.2 serif`: what it doesn't name, it sets to normal.
fn font(words: &[Word], back: bool) -> Vec<What> {
    let said = |italic, bold, small_caps| {
        vec![
            What::Italic(italic),
            What::Bold(bold),
            What::SmallCaps(small_caps),
        ]
    };
    if back {
        return said(None, None, None);
    }
    let is_size = |word: &Word| {
        matches!(word, Word::Length(_))
            || matches!(
                word.name(),
                "xx-small"
                    | "x-small"
                    | "small"
                    | "medium"
                    | "large"
                    | "x-large"
                    | "xx-large"
                    | "smaller"
                    | "larger"
            )
    };
    // The size, and at least a family after it.
    let Some(size) = words[..words.len() - 1].iter().position(is_size) else {
        return Vec::new();
    };
    let has = |test: &dyn Fn(&Word) -> bool| Some(words[..size].iter().any(test));
    said(
        has(&|w| slant(w) == Some(true)),
        has(&|w| weight(w) == Some(true)),
        has(&|w| w.name() == "small-caps"),
    )
}

/// Top, right, bottom, left, from one to four of them.
fn sides(words: &[Word]) -> Option<[f32; 4]> {
    let lengths: Option<Vec<f32>> = words.iter().map(Word::length).collect();
    Some(match lengths?[..] {
        [all] => [all; 4],
        [y, x] => [y, x, y, x],
        [top, x, bottom] => [top, x, bottom, x],
        [top, right, bottom, left] => [top, right, bottom, left],
        _ => return None,
    })
}

/// `none` alone, or beside where the marker goes; beside a kind of marker
/// it is that there is no image.
fn markers(words: &[Word]) -> Option<bool> {
    let place = |w: &&Word| !matches!(w.name(), "inside" | "outside");
    let mut kinds = words.iter().filter(place).peekable();
    kinds.peek()?;
    Some(!kinds.all(|w| w.name() == "none"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `sheets` say of the element with id `x` in `body`.
    fn of(sheets: &[&str], body: &str) -> Declared {
        let text = format!("<html><body>{body}</body></html>");
        let doc = roxmltree::Document::parse(&text).unwrap();
        let node = doc
            .descendants()
            .find(|n| n.attribute("id") == Some("x"))
            .unwrap();
        let sheets = sheets.iter().map(|s| Arc::new(Sheet::parse(s))).collect();
        Rules::new(sheets).of(node)
    }

    /// What `declarations` say.
    fn said(declarations: &str) -> Declared {
        of(&[&format!("p {{ {declarations} }}")], "<p id='x'/>")
    }

    /// Whether `selector` matches `x` in `body`.
    fn hits(selector: &str, body: &str) -> bool {
        of(&[&format!("{selector} {{ font-weight: bold }}")], body).bold == Some(true)
    }

    fn nothing() -> Declared {
        Declared::default()
    }

    #[test]
    fn slant_and_weight() {
        assert_eq!(said("font-style: italic").italic, Some(true));
        assert_eq!(said("font-style: oblique").italic, Some(true));
        assert_eq!(said("font-style: normal").italic, Some(false));
        for (weight, bold) in [
            ("bold", true),
            ("bolder", true),
            ("600", true),
            ("900", true),
            ("500", false),
            ("normal", false),
            ("lighter", false),
        ] {
            assert_eq!(
                said(&format!("font-weight: {weight}")).bold,
                Some(bold),
                "{weight}"
            );
        }
    }

    #[test]
    fn the_font_shorthand_sets_all_it_covers() {
        let font = said("font: italic small-caps bold 1em/1.2 'Some Font', serif");
        assert_eq!(
            (font.italic, font.bold, font.small_caps),
            (Some(true), Some(true), Some(true))
        );
        let font = said("font: 1em serif");
        assert_eq!(
            (font.italic, font.bold, font.small_caps),
            (Some(false), Some(false), Some(false))
        );
        assert_eq!(said("font: 700 12px/14px serif").bold, Some(true));
        // Not a font: no size.
        assert_eq!(said("font: italic"), nothing());
        assert_eq!(said("font: caption"), nothing());
        assert_eq!(said("font: inherit"), nothing());
    }

    #[test]
    fn capitals_and_scripts() {
        assert_eq!(said("font-variant: small-caps").small_caps, Some(true));
        assert_eq!(
            said("font-variant-caps: all-small-caps").small_caps,
            Some(true)
        );
        assert_eq!(said("font-variant: normal").small_caps, Some(false));
        assert_eq!(said("text-transform: uppercase").uppercase, Some(true));
        assert_eq!(said("text-transform: none").uppercase, Some(false));
        assert_eq!(said("vertical-align: super").script, Some(Script::Super));
        assert_eq!(said("vertical-align: sub").script, Some(Script::Sub));
        // Sheets put a `<sup>` back on the baseline to raise it another way.
        assert_eq!(said("vertical-align: baseline").script, None);
    }

    #[test]
    fn alignment_and_indent() {
        for (value, side) in [
            ("center", Side::Center),
            ("right", Side::Right),
            ("end", Side::Right),
            ("left", Side::Start),
            ("justify", Side::Start),
        ] {
            assert_eq!(
                said(&format!("text-align: {value}")).align,
                Some(side),
                "{value}"
            );
        }
        assert_eq!(said("text-indent: 0").indent, Some(0.0));
        assert_eq!(said("text-indent: -1.5em").indent, Some(-1.5));
        assert_eq!(said("text-indent: 5vw").indent, None);
    }

    #[test]
    fn lengths_become_ems() {
        for (value, em) in [
            ("2em", 2.0),
            ("2rem", 2.0),
            ("10%", 2.5),
            ("16px", 1.0),
            ("12pt", 1.0),
            ("1pc", 1.0),
            ("0.5in", 3.0),
            ("2.54cm", 6.0),
            ("25.4mm", 6.0),
            ("2ex", 1.0),
            ("2ch", 1.0),
            ("0in", 0.0),
            ("0", 0.0),
            ("auto", 0.0),
        ] {
            let left = said(&format!("margin-left: {value}")).margin[2];
            assert!((left.unwrap() - em).abs() < 1e-4, "{value}: {left:?}");
        }
        for value in ["5vw", "calc(1em + 2px)", "3", "wide", "1e40em"] {
            assert_eq!(
                said(&format!("margin-left: {value}")).margin[2],
                None,
                "{value}"
            );
        }
    }

    #[test]
    fn margins_in_every_form() {
        let margin = |value: &str| said(&format!("margin: {value}")).margin;
        assert_eq!(margin("1em"), [Some(1.0), Some(1.0), Some(1.0)]);
        assert_eq!(margin("1em 2em"), [Some(1.0), Some(1.0), Some(2.0)]);
        assert_eq!(margin("1em 2em 3em"), [Some(1.0), Some(3.0), Some(2.0)]);
        assert_eq!(margin("1em 2em 3em 4em"), [Some(1.0), Some(3.0), Some(4.0)]);
        assert_eq!(margin("1em 2em 3em 4em 5em"), [None; 3]);
        assert_eq!(margin("0 auto"), [Some(0.0), Some(0.0), Some(0.0)]);
        assert_eq!(
            said("margin-top: 1em; margin-bottom: 2em").margin,
            [Some(1.0), Some(2.0), None]
        );
        assert_eq!(said("padding: 1em 2em").padding_left, Some(2.0));
        assert_eq!(said("padding-left: 3em").padding_left, Some(3.0));
    }

    #[test]
    fn lists_hidden_text_and_breaks() {
        assert_eq!(said("list-style-type: none").markers, Some(false));
        assert_eq!(said("list-style: none inside").markers, Some(false));
        assert_eq!(said("list-style: square").markers, Some(true));
        assert_eq!(said("list-style: square none").markers, Some(true));
        assert_eq!(said("display: none").hidden, Some(true));
        assert_eq!(said("display: block").hidden, Some(false));
        for name in ["page-break-before", "break-before"] {
            assert_eq!(said(&format!("{name}: always")).break_before, Some(true));
            assert_eq!(said(&format!("{name}: right")).break_before, Some(true));
            assert_eq!(said(&format!("{name}: avoid")).break_before, Some(false));
        }
        assert_eq!(said("break-after: page").break_after, Some(true));
        assert_eq!(said("page-break-after: auto").break_after, Some(false));
    }

    #[test]
    fn inherit_takes_back_what_an_earlier_rule_said() {
        assert_eq!(said("font-style: italic; font-style: inherit").italic, None);
        assert_eq!(
            said("font-style: italic; font-style: nonsense").italic,
            Some(true)
        );
    }

    #[test]
    fn names_and_values_in_capitals() {
        assert_eq!(said("FONT-STYLE: ITALIC").italic, Some(true));
        assert_eq!(said("Margin-Left: 2EM").margin[2], Some(2.0));
        assert!(hits("P", "<p id='x'/>"));
    }

    #[test]
    fn the_cascade() {
        let bold = |sheets: &[&str], body: &str| of(sheets, body).bold.unwrap();
        let p = "<p id='x' class='c'/>";
        // Class beats tag and id beats class, whatever their order.
        assert!(bold(&[".c {font-weight:bold} p {font-weight:normal}"], p));
        assert!(bold(
            &["#x {font-weight:bold} .c.c {font-weight:normal}"],
            p
        ));
        // Later beats earlier, in a sheet and between sheets.
        assert!(bold(&["p {font-weight:normal} p {font-weight:bold}"], p));
        assert!(bold(&["p {font-weight:normal}", "p {font-weight:bold}"], p));
        let styled = |style: &str| format!("<p id='x' class='c' style='{style}'/>");
        assert!(bold(
            &["#x {font-weight:normal}"],
            &styled("font-weight: bold")
        ));
        assert!(bold(
            &["p {font-weight:bold !important}"],
            &styled("font-weight: normal")
        ));
        assert!(bold(
            &["#x {font-weight:normal !important}"],
            &styled("font-weight: bold ! important")
        ));
        assert!(bold(
            &["p {font-weight:bold !important} #x {font-weight:normal}"],
            p
        ));
    }

    #[test]
    fn selectors_of_one_element() {
        let p = "<p id='x' class='a b' type='y'/>";
        for selector in [
            "p",
            "*",
            ".a",
            "p.a.b",
            "p#x",
            "*.b",
            "[type]",
            "[type='y']",
            "[type=y]",
            "[class~=\"b\"]",
            "[class^='a']",
            "[class$='b']",
            "[class*=' ']",
            "p[type|='y']",
        ] {
            assert!(hits(selector, p), "{selector}");
        }
        for selector in [
            "div",
            ".c",
            "p.a.c",
            "#y",
            "[type='z']",
            "[class~='a b']",
            "[href]",
            "p:hover",
            "p::first-letter",
            ":not(div)",
            "p:first-child",
            "[class^='']",
        ] {
            assert!(!hits(selector, p), "{selector}");
        }
        assert!(
            of(
                &["@namespace epub 'x'; [epub|type~='note'] {font-weight:bold}"],
                "<p id='x' xmlns:e='http://www.idpf.org/2007/ops' e:type='a note'/>"
            )
            .bold
            .unwrap()
        );
    }

    #[test]
    fn selectors_of_elements_together() {
        let body = "<div class='d'><section><h1/>text<p id='x'/></section></div>";
        for selector in [
            "div p",
            ".d p",
            "section > p",
            "section>p",
            "h1 + p",
            "h1+p",
            "div > section > p",
            "div section > h1 + p",
            "body div p",
        ] {
            assert!(hits(selector, body), "{selector}");
        }
        for selector in [
            "div > p", "p p", "h1 p", "div + p", "p div", "h1 ~ p", "> p", "div >",
        ] {
            assert!(!hits(selector, body), "{selector}");
        }
        // The nearest `b` isn't right in an `a`, the next is.
        assert!(hits("i > b p", "<i><b><u><b><p id='x'/></b></u></b></i>"));
    }

    #[test]
    fn a_selector_that_cannot_be_read_leaves_the_others_in_its_group() {
        let sheet = "a, p::before, b {font-weight:bold}";
        assert_eq!(of(&[sheet], "<a id='x'/>").bold, Some(true));
        assert_eq!(of(&[sheet], "<b id='x'/>").bold, Some(true));
        assert_eq!(of(&[sheet], "<p id='x'/>").bold, None);
    }

    #[test]
    fn at_rules_are_skipped_and_what_follows_them_read() {
        let sheet = "@charset 'utf-8'; @import url(a.css); @media print { p {font-style:italic} }
            @font-face { font-family: x; src: url(y) } <!-- /* c */ p {font-weight:bold} -->";
        let said = of(&[sheet], "<p id='x'/>");
        assert_eq!((said.bold, said.italic), (Some(true), None));
    }

    #[test]
    fn a_bad_declaration_leaves_those_beside_it() {
        let said = said("font-weight: bold; color red; margin: ; *zoom: 1; font-style: italic");
        assert_eq!((said.bold, said.italic), (Some(true), Some(true)));
    }

    #[test]
    fn broken_sheets_are_read_as_far_as_they_go() {
        let p = "<p id='x'/>";
        assert_eq!(of(&["p {font-weight: bold"], p).bold, Some(true));
        assert_eq!(of(&["} p {font-weight: bold}"], p).bold, None);
        assert_eq!(of(&["} a {} p {font-weight: bold}"], p).bold, Some(true));
        assert_eq!(of(&[""], p), nothing());
        assert_eq!(of(&["\u{0}\u{feff}{{{}}}"], p), nothing());
        for open in ["{", "(", "[", "p{", "/*", "p:not(", "'"] {
            of(&[&open.repeat(100_000)], p);
        }
    }

    #[test]
    fn an_element_is_tried_against_few_rules() {
        let sheet: String = (0..2_000)
            .map(|i| format!(".c{i}, .d{i} p {{ font-weight: bold }}\n"))
            .collect();
        let body: String = (0..2_000).map(|i| format!("<i class='c{i}'/>")).collect();
        let text = format!("<html><body>{body}</body></html>");
        let doc = roxmltree::Document::parse(&text).unwrap();
        let rules = Rules::new(vec![Arc::new(Sheet::parse(&sheet))]);
        TRIES.set(0);
        let bold = doc
            .descendants()
            .filter(|n| n.is_element() && rules.of(*n).bold == Some(true));
        assert_eq!(bold.count(), 2_000);
        assert!(TRIES.get() <= 10 * 2_000, "{}", TRIES.get());
    }

    #[test]
    fn a_class_named_twice_is_tried_once() {
        let body = format!("<p id='x' class='{}'/>", "c ".repeat(10_000));
        TRIES.set(0);
        assert_eq!(of(&[".c {font-weight:bold}"], &body).bold, Some(true));
        assert_eq!(TRIES.get(), 1);
    }

    #[test]
    fn a_chapter_that_takes_too_much_work_goes_on_without_its_sheets() {
        let sheet = "i {font-weight:bold}".repeat(1_000);
        let text = format!("<b>{}</b>", "<i/>".repeat(100));
        let doc = roxmltree::Document::parse(&text).unwrap();
        let rules = Rules::with_work(vec![Arc::new(Sheet::parse(&sheet))], 100_100);
        let bold = doc
            .descendants()
            .filter(|n| rules.of(*n).bold == Some(true));
        // Each takes 2,001: a try and a declaration for each rule.
        assert_eq!(bold.count(), 50);
    }

    #[test]
    fn the_work_for_a_hostile_chapter_is_bounded() {
        const WORK: usize = 20_000;
        let one = |css: String| vec![Arc::new(Sheet::parse(&css))];
        let many_classes: String = (0..2000).map(|n| format!("c{n} ")).collect();
        let siblings = "<p/>".repeat(1000);
        let rules = |rule: &str, n: usize| rule.repeat(n);
        let empty = || Arc::new(Sheet::parse(""));
        let small = || Arc::new(Sheet::parse(".a {font-style:italic}"));
        let long = "x+".to_string() + &"p+".repeat(900) + "p {font-style:italic}";
        for (name, sheets, body) in [
            (
                "an element of many classes around it all",
                one(rules(".zz p {font-style:italic}", 100)),
                format!("<div class='{many_classes}'>{siblings}</div>"),
            ),
            (
                "empty sheets",
                (0..2000).map(|_| empty()).collect(),
                siblings.clone(),
            ),
            (
                "small sheets",
                (0..2000).map(|_| small()).collect(),
                siblings.clone(),
            ),
            (
                "one sheet named often",
                vec![small(); 2000],
                siblings.clone(),
            ),
            ("long selectors", one(rules(&long, 20)), siblings.clone()),
        ] {
            let page = format!("<body>{body}</body>");
            let doc = roxmltree::Document::parse(&page).unwrap();
            let rules = Rules::with_work(sheets, WORK);
            LOOKED.set(0);
            for node in doc.descendants().filter(Node::is_element) {
                rules.of(node);
            }
            let looked = LOOKED.get();
            // What is under way when the work is used up is finished.
            assert!(looked <= 3 * WORK, "{name}: {looked}");
        }
    }

    #[test]
    fn a_sheet_named_twice_applies_where_it_is_named_last() {
        let sheet = |css: &str| Arc::new(Sheet::parse(css));
        let (a, b) = (
            sheet("p {font-style:italic}"),
            sheet("p {font-style:normal}"),
        );
        let doc = roxmltree::Document::parse("<p/>").unwrap();
        let italic = |sheets| Rules::new(sheets).of(doc.root_element()).italic;
        assert_eq!(italic(vec![a.clone(), b.clone(), a.clone()]), Some(true));
        assert_eq!(italic(vec![b.clone(), a.clone(), b.clone()]), Some(false));
    }
}
