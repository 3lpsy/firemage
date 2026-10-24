use super::Value;
use anyhow::{Result, bail, ensure};
use base64::Engine;
use quick_xml::{Reader, events::Event};
use std::collections::BTreeMap;

pub fn parse(bytes: &[u8]) -> Result<Value> {
    ensure!(
        bytes.len() <= crate::MAX_REPLY,
        "plist exceeds message limit"
    );
    let mut parser = Parser {
        reader: Reader::from_reader(bytes),
        nodes: 0,
    };
    loop {
        match parser.next()? {
            Event::Decl(_) => {}
            Event::DocType(value) => {
                ensure!(value.as_ref() == b"plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\"", "unsupported plist document type");
            }
            Event::Start(value) if value.name().as_ref() == b"plist" => {
                let attributes = value
                    .attributes()
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                ensure!(
                    attributes.len() == 1
                        && attributes[0].key.as_ref() == b"version"
                        && attributes[0].value.as_ref() == b"1.0",
                    "invalid plist version"
                );
                break;
            }
            _ => bail!("invalid plist root"),
        }
    }
    let event = parser.next()?;
    let value = parser.value(event, 0)?;
    ensure!(
        matches!(parser.next()?, Event::End(end) if end.name().as_ref() == b"plist"),
        "invalid plist root closure"
    );
    ensure!(
        matches!(parser.next()?, Event::Eof),
        "trailing plist content"
    );
    Ok(value)
}

struct Parser<'a> {
    reader: Reader<&'a [u8]>,
    nodes: usize,
}
impl<'a> Parser<'a> {
    fn next(&mut self) -> Result<Event<'a>> {
        loop {
            self.nodes += 1;
            ensure!(self.nodes <= 8192, "plist node limit exceeded");
            let event = self.reader.read_event()?;
            match &event {
                Event::Text(text) if text.as_ref().iter().all(u8::is_ascii_whitespace) => {}
                Event::Comment(_) => {}
                _ => return Ok(event),
            }
        }
    }
    fn value(&mut self, event: Event<'a>, depth: usize) -> Result<Value> {
        ensure!(depth < 32, "plist nesting limit exceeded");
        let (tag, empty) = match event {
            Event::Start(tag) => (tag, false),
            Event::Empty(tag) => (tag, true),
            _ => bail!("invalid plist value"),
        };
        ensure!(
            tag.attributes().next().is_none(),
            "unexpected plist attribute"
        );
        match tag.name().as_ref() {
            b"dict" => {
                let mut values = BTreeMap::new();
                if !empty {
                    loop {
                        let event = self.next()?;
                        if matches!(&event, Event::End(end) if end.name().as_ref() == b"dict") {
                            break;
                        }
                        ensure!(
                            matches!(event, Event::Start(key) if key.name().as_ref() == b"key" && key.attributes().next().is_none()),
                            "invalid plist dictionary key"
                        );
                        let key = self.text(b"key")?;
                        ensure!(
                            !key.is_empty() && key.len() <= 256 && !values.contains_key(&key),
                            "invalid or duplicate plist key"
                        );
                        let event = self.next()?;
                        let value = self.value(event, depth + 1)?;
                        ensure!(values.len() < 1024, "plist dictionary limit exceeded");
                        values.insert(key, value);
                    }
                }
                Ok(Value::Dict(values))
            }
            b"array" => {
                let mut values = Vec::new();
                if !empty {
                    loop {
                        let event = self.next()?;
                        if matches!(&event, Event::End(end) if end.name().as_ref() == b"array") {
                            break;
                        }
                        ensure!(values.len() < 1024, "plist array limit exceeded");
                        values.push(self.value(event, depth + 1)?);
                    }
                }
                Ok(Value::Array(values))
            }
            b"true" | b"false" => {
                if !empty {
                    ensure!(
                        self.text(tag.name().as_ref())?.is_empty(),
                        "invalid plist boolean"
                    );
                }
                Ok(Value::Boolean(tag.name().as_ref() == b"true"))
            }
            b"string" | b"integer" | b"data" => {
                let text = if empty {
                    String::new()
                } else {
                    self.text(tag.name().as_ref())?
                };
                match tag.name().as_ref() {
                    b"string" => Ok(Value::String(text)),
                    b"integer" => {
                        ensure!(
                            !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()),
                            "invalid plist integer"
                        );
                        Ok(Value::Integer(text.parse()?))
                    }
                    _ => {
                        let encoded: Vec<_> =
                            text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
                        Ok(Value::Data(
                            base64::engine::general_purpose::STANDARD.decode(encoded)?,
                        ))
                    }
                }
            }
            _ => bail!("unsupported plist value type"),
        }
    }
    fn text(&mut self, tag: &[u8]) -> Result<String> {
        let mut value = String::new();
        loop {
            self.nodes += 1;
            ensure!(self.nodes <= 8192, "plist node limit exceeded");
            match self.reader.read_event()? {
                Event::Text(text) => value.push_str(&text.unescape()?),
                Event::End(end) if end.name().as_ref() == tag => return Ok(value),
                _ => bail!("invalid plist text"),
            }
        }
    }
}
