//! A small D-Bus client: it blocks, takes what apps send us, and sends numbers and text.
//! The bus only passes on valid messages of its own byte order.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write},
    os::unix::net::UnixStream,
    sync::{Mutex, MutexGuard, PoisonError},
};

/// Structs and entries of dictionaries are lists, too.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(i64),
    Real(f64),
    Text(String),
    Bytes(Vec<u8>),
    List(Vec<Value>),
}

impl Value {
    pub fn number(&self) -> Option<i64> {
        match self {
            Self::Number(number) => Some(*number),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn list(&self) -> &[Value] {
        match self {
            Self::List(list) => list,
            _ => &[],
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    /// Everything is aligned to its size.
    fn align(&mut self, size: usize) {
        self.at = self.at.next_multiple_of(size);
    }

    fn take(&mut self, length: usize) -> Option<&[u8]> {
        let start = self.at;
        self.at = start.checked_add(length)?;
        self.bytes.get(start..self.at)
    }

    fn number<const SIZE: usize>(&mut self) -> Option<[u8; SIZE]> {
        self.align(SIZE);
        self.take(SIZE)?.try_into().ok()
    }

    fn text(&mut self, length: usize) -> Option<String> {
        let text = String::from_utf8_lossy(self.take(length)?).into_owned();
        self.at += 1;
        Some(text)
    }

    /// The next value, whose type is the first one in the signature.
    fn value(&mut self, signature: &mut &[u8]) -> Option<Value> {
        let (kind, rest) = signature.split_first()?;
        *signature = rest;
        Some(match kind {
            b'y' => Value::Number(self.number::<1>()?[0].into()),
            b'n' => Value::Number(i16::from_le_bytes(self.number()?).into()),
            b'q' => Value::Number(u16::from_le_bytes(self.number()?).into()),
            b'i' => Value::Number(i32::from_le_bytes(self.number()?).into()),
            b'b' | b'u' | b'h' => Value::Number(u32::from_le_bytes(self.number()?).into()),
            b'x' | b't' => Value::Number(i64::from_le_bytes(self.number()?)),
            b'd' => Value::Real(f64::from_le_bytes(self.number()?)),
            b's' | b'o' => {
                let length = u32::from_le_bytes(self.number()?);
                Value::Text(self.text(length as usize)?)
            }
            b'g' => {
                let [length] = self.number()?;
                Value::Text(self.text(length.into())?)
            }
            b'v' => {
                let Value::Text(signature) = self.value(&mut &b"g"[..])? else {
                    return None;
                };
                self.value(&mut signature.as_bytes())?
            }
            b'a' => {
                let length = u32::from_le_bytes(self.number()?) as usize;
                let item = *signature;
                *signature = after_type(item)?;
                match item[0] {
                    b'y' => return Some(Value::Bytes(self.take(length)?.to_vec())),
                    b'x' | b't' | b'd' | b'(' | b'{' => self.align(8),
                    _ => {}
                }
                let end = self.at + length;
                let mut list = Vec::new();
                while self.at < end {
                    list.push(self.value(&mut &*item)?);
                }
                Value::List(list)
            }
            b'(' | b'{' => {
                self.align(8);
                let mut list = Vec::new();
                while !matches!(signature.first()?, b')' | b'}') {
                    list.push(self.value(signature)?);
                }
                *signature = &signature[1..];
                Value::List(list)
            }
            _ => return None,
        })
    }
}

/// What follows the first type of a signature.
fn after_type(signature: &[u8]) -> Option<&[u8]> {
    let mut depth = 0;
    for (index, kind) in signature.iter().enumerate() {
        match kind {
            b'a' => continue,
            b'(' | b'{' => depth += 1,
            b')' | b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(&signature[index + 1..]);
        }
    }
    None
}

/// The types we can send in a variant.
pub const VARIANTS: &[u8] = b"sbiu";

/// What a message of ours says.
#[derive(Default)]
pub struct Args {
    signature: String,
    bytes: Vec<u8>,
}

impl Args {
    fn align(&mut self, size: usize) {
        self.bytes
            .resize(self.bytes.len().next_multiple_of(size), 0);
    }

    fn push_text(&mut self, text: &str) {
        self.align(4);
        self.bytes.extend((text.len() as u32).to_le_bytes());
        self.bytes.extend(text.as_bytes());
        self.bytes.push(0);
    }

    /// Start a field of the header with this type.
    fn field(&mut self, field: Field, kind: u8) {
        self.align(8);
        self.bytes.extend([field as u8, 1, kind, 0]);
    }

    pub fn number(mut self, number: u32) -> Self {
        self.signature += "u";
        self.align(4);
        self.bytes.extend(number.to_le_bytes());
        self
    }

    pub fn text(mut self, text: &str) -> Self {
        self.signature += "s";
        self.push_text(text);
        self
    }

    pub fn object(mut self, path: &str) -> Self {
        self.signature += "o";
        self.push_text(path);
        self
    }

    pub fn signed(mut self, number: i32) -> Self {
        self = self.number(number as u32);
        self.signature.pop();
        self.signature += "i";
        self
    }

    fn array(mut self, kind: &str, fill: impl FnOnce(&mut Self)) -> Self {
        self.signature += kind;
        self.push_array(4, fill);
        self
    }

    /// `size`: what its items are aligned to, which isn't part of its length.
    fn push_array(&mut self, size: usize, fill: impl FnOnce(&mut Self)) {
        self.align(4);
        let length = self.bytes.len();
        self.bytes.extend([0; 4]);
        self.align(size);
        let start = self.bytes.len();
        fill(self);
        let bytes = (self.bytes.len() - start) as u32;
        self.bytes[length..length + 4].copy_from_slice(&bytes.to_le_bytes());
    }

    pub fn texts(self, texts: &[&str]) -> Self {
        self.array("as", |it| texts.iter().for_each(|text| it.push_text(text)))
    }

    pub fn numbers(self, numbers: &[u32]) -> Self {
        let bytes = numbers.iter().flat_map(|it| it.to_le_bytes());
        self.array("au", |it| it.bytes.extend(bytes))
    }

    fn push_variant(&mut self, kind: &[u8], value: &Value) {
        self.bytes.push(kind.len() as u8);
        self.bytes.extend(kind);
        self.bytes.push(0);
        self.push(&mut &*kind, value);
    }

    /// Add a value whose type is the first one in the signature, like `Reader::value`.
    fn push(&mut self, signature: &mut &[u8], value: &Value) {
        let Some((kind, rest)) = signature.split_first() else {
            return;
        };
        *signature = rest;
        match (kind, value) {
            (b'a', value) => {
                let item = *signature;
                *signature = after_type(item).unwrap_or_default();
                let size = match item.first() {
                    Some(b'(' | b'{') => 8,
                    _ => 4,
                };
                self.push_array(size, |it| {
                    let values = value.list().iter();
                    values.for_each(|value| it.push(&mut &*item, value));
                });
            }
            (b'(' | b'{', value) => {
                self.align(8);
                value.list().iter().for_each(|it| self.push(signature, it));
                *signature = &signature[1..];
            }
            (b'v', Value::Text(_)) => self.push_variant(b"s", value),
            (b'v', _) => self.push_variant(b"u", value),
            (_, Value::Real(number)) => {
                self.align(8);
                self.bytes.extend(number.to_le_bytes());
            }
            (_, Value::Text(text)) => self.push_text(text),
            (_, value) => {
                self.align(4);
                let number = value.number().unwrap_or_default() as u32;
                self.bytes.extend(number.to_le_bytes());
            }
        }
    }

    /// The type is one of `VARIANTS`.
    pub fn variant(mut self, kind: u8, value: &Value) -> Self {
        self.signature += "v";
        self.push_variant(&[kind], value);
        self
    }

    /// An array of at most one.
    pub fn variants(self, variant: Option<(u8, &Value)>) -> Self {
        self.array("av", |it| {
            if let Some((kind, value)) = variant {
                it.push_variant(&[kind], value);
            }
        })
    }

    /// An empty dictionary.
    pub fn no_options(self) -> Self {
        self.options(&[])
    }

    /// Each with its name and its type.
    pub fn options(mut self, options: &[(&str, &str, Value)]) -> Self {
        self.signature += "a{sv}";
        self.push_array(8, |it| {
            for (name, kind, value) in options {
                it.align(8);
                it.push_text(name);
                it.push_variant(kind.as_bytes(), value);
            }
        });
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Call = 1,
    Reply,
    Error,
    Signal,
}

/// Takes the values of a reply. None is an error.
type Taker = Box<dyn FnOnce(Option<Vec<Value>>) + Send>;

/// The fields of a message's header that we use.
#[derive(Clone, Copy)]
pub enum Field {
    Path = 1,
    Interface,
    Member,
    ErrorName,
    ReplyTo,
    Destination,
    Sender,
    Signature,
}

/// What an app sends us.
pub struct Message {
    pub kind: Kind,
    pub path: String,
    pub member: String,
    pub args: Vec<Value>,
    pub sender: String,
    serial: u32,
    reply_to: u32,
}

struct Writer {
    stream: UnixStream,
    /// Of the last message.
    serial: u32,
    /// By the serial numbers of our calls.
    takers: HashMap<u32, Taker>,
}

/// Any thread can send through it. The one that opened it reads.
#[derive(Default)]
pub struct Connection {
    writer: Mutex<Option<Writer>>,
}

impl Connection {
    /// Say hello to the bus, and get what it sends.
    pub fn open(&self, path: &str) -> Result<BufReader<UnixStream>> {
        let mut stream = UnixStream::connect(path)?;
        stream.write_all(b"\0AUTH ANONYMOUS 6c64\r\nBEGIN\r\n")?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if !line.starts_with("OK") {
            return Err(Error::other(format!("refused: {line:?}")));
        }
        let last = self.writer().replace(Writer {
            stream,
            serial: 0,
            takers: HashMap::new(),
        });
        // Not with the lock: those that waited for a reply may send something.
        drop(last);
        self.call_bus("Hello", Args::default());
        Ok(reader)
    }

    fn writer(&self) -> MutexGuard<'_, Option<Writer>> {
        self.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_open(&self) -> bool {
        self.writer().is_some()
    }

    pub fn call_bus(&self, member: &str, args: Args) {
        let bus = "org.freedesktop.DBus";
        let fields = [
            (Field::Path, "/org/freedesktop/DBus"),
            (Field::Interface, bus),
            (Field::Member, member),
            (Field::Destination, bus),
        ];
        self.send(Kind::Call, &fields, None, args);
    }

    /// Call `member` of the interface at a path of an app. The reading thread hands over the reply.
    pub fn call(
        &self,
        [app, path, interface, member]: [&str; 4],
        args: Args,
        taker: impl FnOnce(Option<Vec<Value>>) + Send + 'static,
    ) {
        let fields = [
            (Field::Path, path),
            (Field::Interface, interface),
            (Field::Member, member),
            (Field::Destination, app),
        ];
        self.write(Kind::Call, &fields, None, args, Some(Box::new(taker)));
    }

    /// A reply or an error came.
    pub fn take(&self, message: Message) {
        // Without the lock: it may call again.
        let taker = self
            .writer()
            .as_mut()
            .and_then(|it| it.takers.remove(&message.reply_to));
        match (taker, message.kind) {
            (Some(taker), Kind::Reply) => taker(Some(message.args)),
            (Some(taker), _) => taker(None),
            (None, Kind::Error) => log::warn!("D-Bus error: {:?}", message.args),
            _ => {}
        }
    }

    /// `Err` has the name of the error.
    pub fn answer(&self, call: &Message, answer: std::result::Result<Args, &str>) {
        let to = (Field::Destination, call.sender.as_str());
        let serial = Some(call.serial);
        match answer {
            Ok(args) => self.send(Kind::Reply, &[to], serial, args),
            Err(name) => {
                let fields = [to, (Field::ErrorName, name)];
                self.send(Kind::Error, &fields, serial, Args::default());
            }
        }
    }

    pub fn send(&self, kind: Kind, fields: &[(Field, &str)], reply_to: Option<u32>, args: Args) {
        self.write(kind, fields, reply_to, args, None);
    }

    fn write(
        &self,
        kind: Kind,
        fields: &[(Field, &str)],
        reply_to: Option<u32>,
        args: Args,
        taker: Option<Taker>,
    ) {
        let mut writer = self.writer();
        let Some(Writer {
            stream,
            serial,
            takers,
        }) = writer.as_mut()
        else {
            return;
        };
        *serial += 1;
        if let Some(taker) = taker {
            takers.insert(*serial, taker);
        }

        let mut header = Args::default();
        if let Some(serial) = reply_to {
            header.field(Field::ReplyTo, b'u');
            header.bytes.extend(serial.to_le_bytes());
        }
        for (field, text) in fields {
            let kind = if let Field::Path = field { b'o' } else { b's' };
            header.field(*field, kind);
            header.push_text(text);
        }
        header.field(Field::Signature, b'g');
        header.bytes.push(args.signature.len() as u8);
        header.bytes.extend(args.signature.as_bytes());
        header.bytes.push(0);
        let length = header.bytes.len() as u32;
        header.align(8);

        let mut message = vec![b'l', kind as u8, 0, 1];
        for number in [args.bytes.len() as u32, *serial, length] {
            message.extend(number.to_le_bytes());
        }
        message.extend(header.bytes);
        message.extend(args.bytes);
        if let Err(error) = stream.write_all(&message) {
            log::warn!("Failed to write to D-Bus: {error}");
            // As in `open`.
            let _last = writer.take();
            drop(writer);
        }
    }
}

/// Wait for the next message.
pub fn read(reader: &mut impl Read) -> Result<Message> {
    let mut bytes = vec![0; 16];
    reader.read_exact(&mut bytes)?;
    let length = |at: usize| {
        let bytes = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        u32::from_le_bytes(bytes) as usize
    };
    let rest = length(12).next_multiple_of(8) + length(4);
    bytes.resize(16 + rest, 0);
    reader.read_exact(&mut bytes[16..])?;
    parse(&bytes).ok_or_else(|| Error::from(ErrorKind::InvalidData))
}

fn parse(bytes: &[u8]) -> Option<Message> {
    let mut reader = Reader { bytes, at: 0 };
    let header = reader.value(&mut &b"(yyyyuua(yv))"[..])?;
    reader.align(8);
    let [_, kind, _, _, _, serial, fields] = header.list() else {
        return None;
    };
    let field = |name: Field| {
        let fields = fields.list().iter().map(Value::list);
        let mut found = fields.filter(|it| it[0].number() == Some(name as i64));
        found.next().map(|it| &it[1])
    };
    let text = |name: Field| field(name).and_then(Value::text).unwrap_or_default();
    let mut signature = text(Field::Signature).as_bytes();
    let mut args = Vec::new();
    while !signature.is_empty() {
        args.push(reader.value(&mut signature)?);
    }
    Some(Message {
        kind: match kind.number()? {
            1 => Kind::Call,
            2 => Kind::Reply,
            3 => Kind::Error,
            _ => Kind::Signal,
        },
        path: text(Field::Path).into(),
        member: text(Field::Member).into(),
        args,
        sender: text(Field::Sender).into(),
        serial: serial.number()? as u32,
        reply_to: field(Field::ReplyTo).and_then(Value::number).unwrap_or(0) as u32,
    })
}
