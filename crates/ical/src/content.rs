//! Content lines, the layer iCalendar and vCard share (RFC 5545 3.1, RFC 6350 3.2): lines cut in pieces, names,
//! parameters and values, and the components they stand in.
//!
//! **Nothing is lost.** A property keeps its name, its parameters and its value exactly as they were written, so
//! one nobody here knows, or nobody changed, is written back as it came, apart from where its line is folded.
//!
//! **Read is what programs write**, not only what the standard allows: lines that end with LF or CR alone, a
//! letter cut in two by the folding, text whose line breaks were not escaped, quotes in the wrong place, bytes
//! that are no UTF-8. What cannot be a property at all is left out and counted ([`Document::left_out`]).
//!
//! **Written is only what the standard allows.** A value never holds a line break or a control character: these are taken out
//! when it is read and when it is made, so nothing in a value can become a property of its own.

use std::fmt;

use crate::error::ReadError;

/// The largest file that is read. A calendar with 50,000 events has about 40 MB.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
/// The most components inside one another. RFC 9073 comes to four.
pub const MAX_DEPTH: usize = 8;
/// The most properties, parameters and components of one file together: they take more memory than their text.
pub const MAX_PIECES: usize = 3_000_000;
/// How long a line is before it is folded, in bytes.
const LINE: usize = 75;

/// A parameter of a property: `;NAME=value,value`.
#[derive(Clone, PartialEq, Eq)]
pub struct Parameter {
    name: Box<str>,
    /// What stands after `=`, as it is written; `None` without one, as vCard 2.1 has it (`TEL;HOME:`).
    raw: Option<Box<str>>,
}

impl Parameter {
    /// A parameter with one value.
    fn new(name: &str, value: &str) -> Self {
        Self {
            name: name.into(),
            raw: Some(quote(value).into()),
        }
    }

    /// Its name, as it is written. Names are the same in capitals and small letters.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether it is called `name`.
    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    /// Whether it has no `=`.
    pub(crate) fn is_bare(&self) -> bool {
        self.raw.is_none()
    }

    /// Its values, without quotes and with the letters of RFC 6868 (`^n`, `^'`, `^^`) read.
    pub fn values(&self) -> impl Iterator<Item = String> + '_ {
        let mut rest = self.raw.as_deref();
        let mut closes = true;
        std::iter::from_fn(move || {
            let text = rest?;
            let (value, after) = next_value(text, &mut closes);
            rest = after;
            Some(uncaret(value))
        })
    }

    /// All of it as the one value it can only have: a comma without quotes round it is a letter of it.
    fn whole(&self) -> Option<String> {
        let raw = self.raw.as_deref()?;
        if raw.starts_with('"') {
            return self.values().next();
        }
        Some(uncaret(raw))
    }
}

/// The first of several values, and what comes after its comma. `closes` says whether a quote may still close a value: once none does,
/// none after it will, and nobody looks again.
fn next_value<'a>(text: &'a str, closes: &mut bool) -> (&'a str, Option<&'a str>) {
    if *closes && let Some(inside) = text.strip_prefix('"') {
        // The quote that closes has a comma or nothing after it; others belong to the value.
        let mut from = 0;
        while let Some(at) = inside[from..].find('"') {
            let after = &inside[from + at + 1..];
            if after.is_empty() {
                return (&inside[..from + at], None);
            }
            if let Some(after) = after.strip_prefix(',') {
                return (&inside[..from + at], Some(after));
            }
            from += at + 1;
        }
        *closes = false;
    }
    match text.split_once(',') {
        Some((value, after)) => (value, Some(after)),
        None => (text, None),
    }
}

fn uncaret(text: &str) -> String {
    if !text.contains('^') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        let read = match letters.peek() {
            Some('n') => '\n',
            Some('\'') => '"',
            Some('^') => '^',
            _ => {
                out.push(letter);
                continue;
            }
        };
        if letter == '^' {
            letters.next();
            out.push(read);
        } else {
            out.push(letter);
        }
    }
    out
}

/// A parameter's value as it is written: RFC 6868's letters, and quotes where they are needed.
fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    let mut is_quoted = false;
    for letter in value.replace("\r\n", "\n").chars() {
        match letter {
            '\n' | '\r' => out.push_str("^n"),
            '"' => out.push_str("^'"),
            '^' => out.push_str("^^"),
            letter if is_control(letter) => {}
            letter => {
                is_quoted |= matches!(letter, ':' | ';' | ',');
                out.push(letter);
            }
        }
    }
    if is_quoted { format!("\"{out}\"") } else { out }
}

/// What no line may hold. A tab may stand in text.
fn is_control(letter: char) -> bool {
    letter.is_ascii_control() && letter != '\t'
}

/// A property: `group.NAME;PARAMETER=value:value`.
#[derive(Clone, PartialEq, Eq)]
pub struct Property {
    group: Option<Box<str>>,
    name: Box<str>,
    parameters: Vec<Parameter>,
    value: String,
}

impl fmt::Debug for Property {
    /// The name and the sizes: values are people's.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}({} parameters, {} bytes)",
            self.name,
            self.parameters.len(),
            self.value.len()
        )
    }
}

impl fmt::Debug for Parameter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Parameter({})", self.name)
    }
}

impl Property {
    /// A property whose value is written as it is given, without line breaks and control characters. The name is
    /// one of ours.
    pub(crate) fn raw(name: &str, value: impl AsRef<str>) -> Self {
        Self {
            group: None,
            name: name.into(),
            parameters: Vec::new(),
            value: value
                .as_ref()
                .chars()
                .filter(|letter| !is_control(*letter))
                .collect(),
        }
    }

    /// A property with text, which is escaped.
    pub(crate) fn text(name: &str, text: &str) -> Self {
        Self::raw(name, crate::text::escape(text))
    }

    /// The same with one more parameter.
    pub(crate) fn with(mut self, name: &str, value: &str) -> Self {
        self.set_parameter(name, Some(value));
        self
    }

    /// The same with one more parameter that has several values: `;NAME=A,B`.
    pub(crate) fn with_list(mut self, name: &str, values: &[&str]) -> Self {
        let values: Vec<String> = values.iter().map(|value| quote(value)).collect();
        self.parameters.push(Parameter {
            name: name.into(),
            raw: Some(values.join(",").into()),
        });
        self
    }

    /// The same in a group.
    pub(crate) fn in_group(mut self, group: Option<&str>) -> Self {
        self.group = group.map(Into::into);
        self
    }

    /// Its group: `item1` of `item1.EMAIL` (vCard).
    #[must_use]
    pub fn group(&self) -> Option<&str> {
        self.group.as_deref()
    }

    /// Its name, as it is written. Names are the same in capitals and small letters.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether it is called `name`.
    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    /// Its value, as it is written: text is still escaped.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Its value read as text.
    #[must_use]
    pub fn as_text(&self) -> String {
        crate::text::unescape(&self.value)
    }

    /// Its parameters.
    #[must_use]
    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    /// The first value of the parameter `name`. A time is in one zone, so `TZID=Amsterdam, Berlin` is one name, also without the quotes
    /// it should have.
    #[must_use]
    pub fn parameter(&self, name: &str) -> Option<String> {
        if name.eq_ignore_ascii_case("TZID") {
            let mut zones = self.parameters.iter().filter(|known| known.is(name));
            return zones.find_map(Parameter::whole);
        }
        self.parameter_values(name).next()
    }

    /// Every value of the parameter `name`, which may be there more than once (`TYPE=home;TYPE=cell`).
    pub fn parameter_values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = String> + 'a {
        self.parameters
            .iter()
            .filter(move |parameter| parameter.is(name))
            .flat_map(Parameter::values)
            .flat_map(move |value| {
                // RFC 6350's own examples put all types in one pair of quotes: `TYPE="voice,home"`.
                let is_list = name.eq_ignore_ascii_case("TYPE") && value.contains(',');
                if is_list {
                    value.split(',').map(str::to_owned).collect()
                } else {
                    vec![value]
                }
            })
    }

    /// Whether the parameter `name` has `value` among its values, in capitals or small letters.
    pub(crate) fn has(&self, name: &str, value: &str) -> bool {
        self.parameter_values(name)
            .any(|found| found.eq_ignore_ascii_case(value))
    }

    pub(crate) fn set_value(&mut self, value: impl AsRef<str>) {
        self.value = Self::raw("", value).value;
    }

    /// Sets a parameter where it stands, or takes it out.
    pub(crate) fn set_parameter(&mut self, name: &str, value: Option<&str>) {
        let at = self.parameters.iter().position(|known| known.is(name));
        self.parameters.retain(|known| !known.is(name));
        if let Some(value) = value {
            let at = at.unwrap_or(usize::MAX).min(self.parameters.len());
            self.parameters.insert(at, Parameter::new(name, value));
        }
    }

    /// Writes `;TYPE=a;TYPE=b`: one for each value, which every program reads.
    pub(crate) fn set_parameter_values(&mut self, name: &str, values: &[&str]) {
        self.set_parameter(name, None);
        self.parameters
            .extend(values.iter().map(|value| Parameter::new(name, value)));
    }

    pub(crate) fn parameters_mut(&mut self) -> &mut Vec<Parameter> {
        &mut self.parameters
    }

    /// Reads one line. `None` when it is no property.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let end = line.find([':', ';'])?;
        let full = line[..end].trim();
        let is_name = |text: &str| {
            !text.is_empty()
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        };
        let (group, name) = match full.rsplit_once('.') {
            Some((group, name)) => (Some(group), name),
            None => (None, full),
        };
        if !is_name(name) || !group.is_none_or(|group| group.split('.').all(is_name)) {
            return None;
        }
        // `END;:VEVENT` is no property: written again without what it lacks, it would end the event.
        if ["BEGIN", "END"]
            .iter()
            .any(|mark| mark.eq_ignore_ascii_case(name))
        {
            return None;
        }
        let (parameters, value) = parse_parameters(&line[end..])?;
        Some(Self {
            group: group.map(Into::into),
            name: name.into(),
            parameters,
            value: value.to_owned(),
        })
    }

    fn write(&self, out: &mut Writer) {
        out.line.clear();
        if let Some(group) = &self.group {
            out.line.push_str(group);
            out.line.push('.');
        }
        out.line.push_str(&self.name);
        for parameter in &self.parameters {
            out.line.push(';');
            out.line.push_str(&parameter.name);
            if let Some(raw) = &parameter.raw {
                out.line.push('=');
                out.line.push_str(raw);
            }
        }
        out.line.push(':');
        out.line.push_str(&self.value);
        // It would take the next line with it when it is read. At the end of all lines it says nothing.
        while out.line.ends_with('=') && head_says(out.line.as_bytes(), b"QUOTED-PRINTABLE") {
            out.line.pop();
        }
        out.fold();
    }
}

/// Reads `;A=1;B="2":value`, from the first `;` or `:` on. Without a `:` it is no property.
fn parse_parameters(text: &str) -> Option<(Vec<Parameter>, &str)> {
    let mut parameters = Vec::new();
    let mut rest = text;
    // Once no quote closes, none after it does either: looking again and again would take for ever.
    let mut closes = true;
    loop {
        if let Some(value) = rest.strip_prefix(':') {
            return Some((parameters, value));
        }
        rest = rest.strip_prefix(';')?;
        let name_end = rest.find(['=', ';', ':'])?;
        let name = rest[..name_end].trim();
        let mut raw = None;
        if rest[name_end..].starts_with('=') {
            let after = &rest[name_end + 1..];
            let end = values_end(after, &mut closes)?;
            raw = Some(after[..end].into());
            rest = &after[end..];
        } else {
            rest = &rest[name_end..];
        }
        // `;;` and `;=x` say nothing.
        if !name.is_empty() {
            parameters.push(Parameter {
                name: name.into(),
                raw,
            });
        }
    }
}

/// Where the values of a parameter end: at the `;` or `:` outside quotes.
fn values_end(text: &str, closes: &mut bool) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = 0;
    loop {
        if *closes && bytes.get(at) == Some(&b'"') {
            let closing = (at + 1..bytes.len()).find(|&end| {
                bytes[end] == b'"' && matches!(bytes.get(end + 1), Some(b',' | b';' | b':'))
            });
            match closing {
                Some(end) => at = end + 1,
                None => *closes = false,
            }
        }
        at += text[at..].find([',', ';', ':'])?;
        if bytes[at] != b',' {
            return Some(at);
        }
        at += 1;
    }
}

/// A component: what stands between `BEGIN:NAME` and `END:NAME`.
#[derive(Clone, PartialEq, Eq)]
pub struct Component {
    name: Box<str>,
    properties: Vec<Property>,
    components: Vec<Self>,
}

impl fmt::Debug for Component {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}({} properties, {} components)",
            self.name,
            self.properties.len(),
            self.components.len()
        )
    }
}

impl Component {
    /// An empty one. The name is one of ours.
    pub(crate) fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            properties: Vec::new(),
            components: Vec::new(),
        }
    }

    /// Its name, as it is written.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether it is a `name`.
    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    /// Its properties in order.
    #[must_use]
    pub fn properties(&self) -> &[Property] {
        &self.properties
    }

    /// The components in it, in order.
    #[must_use]
    pub fn components(&self) -> &[Self] {
        &self.components
    }

    /// The first property called `name`.
    #[must_use]
    pub fn property(&self, name: &str) -> Option<&Property> {
        self.properties.iter().find(|property| property.is(name))
    }

    /// Every property called `name`.
    pub fn all<'a>(&'a self, name: &'a str) -> impl DoubleEndedIterator<Item = &'a Property> + 'a {
        self.properties
            .iter()
            .filter(move |property| property.is(name))
    }

    /// The text of the first property called `name`; `None` when it is not there or empty.
    pub(crate) fn text(&self, name: &str) -> Option<String> {
        self.property(name)
            .map(Property::as_text)
            .filter(|text| !text.is_empty())
    }

    /// The value of the first property called `name`, without space around it; `None` when it is not there or
    /// empty.
    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        self.property(name)
            .map(|property| property.value().trim())
            .filter(|value| !value.is_empty())
    }

    pub(crate) fn properties_mut(&mut self) -> &mut Vec<Property> {
        &mut self.properties
    }

    pub(crate) fn components_mut(&mut self) -> &mut Vec<Self> {
        &mut self.components
    }

    pub(crate) fn push(&mut self, property: Property) {
        self.properties.push(property);
    }

    pub(crate) fn remove(&mut self, name: &str) {
        self.properties.retain(|property| !property.is(name));
    }

    /// Puts `property` where the first of its name stands and takes the others out.
    pub(crate) fn set(&mut self, property: Property) {
        self.replace_all(&property.name.clone(), vec![property]);
    }

    /// Puts `properties` where the first one called `name` stands, or at the end, and takes out the ones that
    /// were there.
    pub(crate) fn replace_all(&mut self, name: &str, properties: Vec<Property>) {
        let at = self
            .properties
            .iter()
            .position(|property| property.is(name))
            .unwrap_or(self.properties.len());
        self.remove(name);
        self.properties.splice(at..at, properties);
    }

    /// Writes it, with CRLF and lines of at most 75 bytes.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = Writer::default();
        self.write(&mut out);
        out.text
    }

    pub(crate) fn write(&self, out: &mut Writer) {
        out.begin(&self.name);
        for property in &self.properties {
            property.write(out);
        }
        for component in &self.components {
            component.write(out);
        }
        out.end(&self.name);
    }
}

/// Text on its way out.
#[derive(Default)]
pub(crate) struct Writer {
    text: String,
    line: String,
}

impl Writer {
    pub(crate) fn begin(&mut self, name: &str) {
        self.mark("BEGIN:", name);
    }

    pub(crate) fn end(&mut self, name: &str) {
        self.mark("END:", name);
    }

    fn mark(&mut self, what: &str, name: &str) {
        self.line.clear();
        self.line.push_str(what);
        self.line.push_str(name);
        self.fold();
    }

    pub(crate) fn property(&mut self, property: &Property) {
        property.write(self);
    }

    pub(crate) fn into_text(self) -> String {
        self.text
    }

    /// Puts the line into the text in pieces that do not cut a letter.
    fn fold(&mut self) {
        let mut rest = self.line.as_str();
        let mut room = LINE;
        while rest.len() > room {
            // At least one letter fits, as none has more than four bytes.
            let (piece, after) = rest.split_at(rest.floor_char_boundary(room));
            self.text.extend([piece, "\r\n "]);
            rest = after;
            room = LINE - 1;
        }
        self.text.extend([rest, "\r\n"]);
    }
}

/// What a file holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Document {
    /// The components that stand in no other.
    pub components: Vec<Component>,
    /// How many lines were left out because they are no property.
    pub left_out: usize,
    /// It ends in the middle of a component: something is missing.
    pub is_cut: bool,
}

/// Properties whose text goes on in the next line when a program forgot to escape a line break.
const TEXTS: [&str; 7] = [
    "DESCRIPTION",
    "SUMMARY",
    "LOCATION",
    "COMMENT",
    "CONTACT",
    "NOTE",
    "X-ALT-DESC",
];

impl Document {
    /// Reads a file.
    ///
    /// # Errors
    /// When it is too large or its components are too deep in one another.
    pub fn read(bytes: &[u8]) -> Result<Self, ReadError> {
        if bytes.len() > MAX_BYTES {
            return Err(ReadError::TooLarge);
        }
        let decoded = from_utf16(bytes);
        let bytes = decoded.as_deref().map_or(bytes, str::as_bytes);
        let mut lines = Lines {
            rest: bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes),
            line: Vec::new(),
        };
        let mut reading = Reading::default();
        while let Some(line) = lines.next_line() {
            reading.line(&line)?;
        }
        while !reading.open.is_empty() {
            reading.done.is_cut = true;
            reading.close();
        }
        Ok(reading.done)
    }
}

#[derive(Default)]
struct Reading {
    done: Document,
    open: Vec<Component>,
    pieces: usize,
}

impl Reading {
    fn line(&mut self, line: &str) -> Result<(), ReadError> {
        let marks = |word: &str| {
            line.get(..word.len())
                .filter(|start| start.eq_ignore_ascii_case(word))
                .map(|_| line[word.len()..].trim())
        };
        if let Some(name) = marks("BEGIN:") {
            if self.open.len() == MAX_DEPTH {
                return Err(ReadError::TooDeep);
            }
            self.count(1)?;
            self.open.push(Component::new(name));
            return Ok(());
        }
        if let Some(name) = marks("END:") {
            // One that was not closed ends with the one around it; one that was never open is nothing.
            if let Some(at) = self.open.iter().rposition(|open| open.is(name)) {
                while self.open.len() > at {
                    self.close();
                }
            } else {
                self.done.left_out += 1;
            }
            return Ok(());
        }
        let property = Property::parse(line);
        self.count(
            1 + property
                .as_ref()
                .map_or(0, |property| property.parameters.len()),
        )?;
        let Some(open) = self.open.last_mut() else {
            self.done.left_out += 1;
            return Ok(());
        };
        if let Some(property) = property {
            open.properties.push(property);
            return Ok(());
        }
        match open.properties.last_mut() {
            Some(last) if TEXTS.iter().any(|name| last.is(name)) => {
                last.value.push_str("\\n");
                last.value.push_str(line);
            }
            _ => self.done.left_out += 1,
        }
        Ok(())
    }

    fn count(&mut self, pieces: usize) -> Result<(), ReadError> {
        self.pieces += pieces;
        if self.pieces > MAX_PIECES {
            return Err(ReadError::TooManyPieces);
        }
        Ok(())
    }

    fn close(&mut self) {
        let Some(closed) = self.open.pop() else {
            return;
        };
        match self.open.last_mut() {
            Some(around) => around.components.push(closed),
            None => self.done.components.push(closed),
        }
    }
}

/// The lines of a file, put together again.
struct Lines<'a> {
    rest: &'a [u8],
    line: Vec<u8>,
}

impl Lines<'_> {
    /// Moves the next line as it stands in the file to the end of `line`.
    fn take_piece(&mut self) {
        let end = self
            .rest
            .iter()
            .position(|byte| matches!(byte, b'\r' | b'\n'))
            .unwrap_or(self.rest.len());
        let (piece, after) = self.rest.split_at(end);
        self.line.extend(
            piece
                .iter()
                .filter(|byte| !byte.is_ascii_control() || matches!(**byte, b'\t' | ESCAPE)),
        );
        self.rest = after
            .strip_prefix(b"\r\n")
            .unwrap_or_else(|| after.get(1..).unwrap_or_default());
    }

    fn next_line(&mut self) -> Option<String> {
        loop {
            if self.rest.is_empty() {
                return None;
            }
            self.line.clear();
            self.take_piece();
            loop {
                if matches!(self.rest.first(), Some(b' ' | b'\t')) {
                    self.rest = &self.rest[1..];
                    self.take_piece();
                } else if self.line.ends_with(b"=") && is_quoted_printable(&self.line) {
                    // vCard 2.1: "=" at the end of a line, and the next one belongs to it.
                    self.line.pop();
                    if self.rest.is_empty() {
                        break;
                    }
                    self.take_piece();
                } else {
                    break;
                }
            }
            if self
                .line
                .iter()
                .any(|byte| !byte.is_ascii_whitespace() && *byte != ESCAPE)
            {
                break;
            }
        }
        // By the line, not by the file: one bad line does not spoil the others. The bytes are decoded only
        // now because the folding of some programs cuts letters in two.
        let mut line = match std::str::from_utf8(&self.line) {
            _ if self.line.windows(3).any(is_japanese) => {
                from_charset(&self.line, Some("iso-2022-jp"))
            }
            Ok(line) => line.to_owned(),
            Err(_) => from_its_charset(&self.line),
        };
        line.retain(|letter| letter != char::from(ESCAPE));
        Some(line)
    }
}

/// What starts a mark of ISO-2022, by which bytes of ASCII become other letters.
const ESCAPE: u8 = 0x1B;

/// Whether these three bytes are the mark after which ISO-2022-JP writes kanji. They mean nothing else, whatever charset the line
/// says.
fn is_japanese(bytes: &[u8]) -> bool {
    matches!(bytes, [ESCAPE, b'$', b'@' | b'B'])
}

/// Whether the parameters of a line say `QUOTED-PRINTABLE`.
fn is_quoted_printable(line: &[u8]) -> bool {
    // Parameters of this kind are short; a long head is something else. Looked at again for every line that is added.
    line.iter()
        .take(201)
        .position(|byte| *byte == b':')
        .is_some_and(|end| head_says(&line[..=end], b"QUOTED-PRINTABLE"))
}

/// Whether `word` stands before the first `:` of a line.
fn head_says(line: &[u8], word: &[u8]) -> bool {
    let head = line.split(|byte| *byte == b':').next().unwrap_or_default();
    head.windows(word.len())
        .any(|part| part.eq_ignore_ascii_case(word))
}

/// What a line is that is no UTF-8: vCard 2.1 says it in the line (`;CHARSET=ISO-8859-9:`).
fn from_its_charset(line: &[u8]) -> String {
    let head = line.split(|byte| *byte == b':').next().unwrap_or_default();
    let charset = head.is_ascii().then(|| {
        let head = String::from_utf8_lossy(head).into_owned();
        Property::parse(&format!("{head}:"))?.parameter("CHARSET")
    });
    from_charset(line, charset.flatten().as_deref())
}

/// The charset a name stands for. The names mail has besides those of the web are those `crates/mime` reads, so that a card says the
/// same in a message and in a file.
fn encoding(name: &str) -> Option<&'static encoding_rs::Encoding> {
    let name = name.trim().to_ascii_lowercase();
    let name = match name.as_str() {
        "cp932" | "windows-932" => "shift_jis",
        "cp936" | "ms936" | "windows-936" => "gbk",
        "cp949" | "ms949" | "ks_c_5601" | "ksc5601" => "euc-kr",
        "cp950" | "ms950" | "windows-950" => "big5",
        "cp874" => "windows-874",
        "iso-2022-jp-1" | "iso-2022-jp-2" | "iso-2022-jp-ms" | "cp50220" | "cp50221" => {
            "iso-2022-jp"
        }
        name => name,
    };
    // Those two are for browsers: one reads nothing at all, the other private characters.
    encoding_rs::Encoding::for_label(name.as_bytes())
        .filter(|known| *known != encoding_rs::REPLACEMENT && *known != encoding_rs::X_USER_DEFINED)
}

/// Text in a charset, which is most likely windows-1252 where none is said or nobody knows it.
pub(crate) fn from_charset(bytes: &[u8], name: Option<&str>) -> String {
    let known = name.and_then(encoding);
    match known.filter(|known| *known != encoding_rs::WINDOWS_1252) {
        Some(known) => known.decode_without_bom_handling(bytes).0.into_owned(),
        None => from_windows_1252(bytes),
    }
}

/// A file in UTF-16, which has a mark at its start. Address books on a Mac once wrote them.
fn from_utf16(bytes: &[u8]) -> Option<String> {
    let read: fn([u8; 2]) -> u16 = match bytes.get(..2)? {
        [0xFF, 0xFE] => u16::from_le_bytes,
        [0xFE, 0xFF] => u16::from_be_bytes,
        _ => return None,
    };
    let (units, _) = bytes[2..].as_chunks::<2>();
    let letters = char::decode_utf16(units.iter().map(|unit| read(*unit)));
    Some(
        letters
            .map(|letter| letter.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect(),
    )
}

/// The letters windows-1252 has at 0x80 to 0x9F; elsewhere it is Latin-1.
const WINDOWS_1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

/// What is no UTF-8 is most likely this. No byte is refused, so nothing is lost.
fn from_windows_1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| match byte {
            0x80..=0x9F => WINDOWS_1252[usize::from(byte - 0x80)],
            byte => char::from(*byte),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(property: &Property) -> String {
        let mut component = Component::new("X");
        component.push(property.clone());
        let text = component.to_text();
        text.trim_start_matches("BEGIN:X\r\n")
            .trim_end_matches("\r\nEND:X\r\n")
            .to_owned()
    }

    #[test]
    fn parameters_hold_anything() {
        let evil = "a\"b^c:d;e,f\r\ng\u{7}^n";
        let property = Property::raw("X-A", "1")
            .with("CN", evil)
            .with_list("TYPE", &["a,b", "c"]);
        let written = line(&property);
        assert!(!written.contains(['\r', '\n']), "{written}");
        let read = Property::parse(&written).unwrap();
        assert_eq!(read.parameter("cn").as_deref(), Some("a\"b^c:d;e,f\ng^n"));
        assert_eq!(read, property);
    }

    #[test]
    fn quotes_as_programs_write_them() {
        let name = |text: &str| Property::parse(text).unwrap().parameter("CN");
        for (text, expected) in [
            ("A;CN=\"a:b\":x", "a:b"),
            ("A;CN=a \"b\" c:x", "a \"b\" c"),
            ("A;CN=\"a \"b\" c\":x", "a \"b\" c"),
            ("A;CN=\"\":x", ""),
            ("A;CN=:x", ""),
        ] {
            assert_eq!(name(text).as_deref(), Some(expected), "{text}");
        }
        let several = Property::parse("A;TYPE=\"a,b\",c;TYPE=d:x").unwrap();
        assert_eq!(
            several.parameter_values("TYPE").collect::<Vec<_>>(),
            ["a", "b", "c", "d"]
        );
        let several = Property::parse("A;MEMBER=\"mailto:a,b\",c:x").unwrap();
        assert_eq!(
            several.parameter_values("MEMBER").collect::<Vec<_>>(),
            ["mailto:a,b", "c"]
        );
        for broken in [
            "",
            "x",
            ":x",
            ";A=1:x",
            "A;B=1",
            "A B:x",
            "é:x",
            ".A:x",
            "A;B",
            "END;:X",
            "begin;=1:X",
            "a.END:X",
        ] {
            assert!(Property::parse(broken).is_none(), "{broken}");
        }
    }

    #[test]
    fn lines_are_folded_between_letters() {
        let property = Property::raw("A", "é".repeat(100));
        let written = line(&property);
        for part in written.split("\r\n") {
            assert!(part.len() <= 75);
        }
        assert_eq!(
            written.replace("\r\n ", ""),
            format!("A:{}", "é".repeat(100))
        );
    }

    #[test]
    fn only_the_property_in_question_changes() {
        let mut component = Component::new("X");
        for text in ["A:1", "B:1", "A:2", "C:1"] {
            component.push(Property::parse(text).unwrap());
        }
        component.set(Property::raw("a", "3"));
        component.remove("C");
        assert_eq!(component.to_text(), "BEGIN:X\r\na:3\r\nB:1\r\nEND:X\r\n");
    }
}
