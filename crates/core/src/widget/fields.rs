//! Reads the parts of a TOML table one by one. Every mistake names the exact place, and anything
//! left over at the end is a mistake too, so a typo never goes unnoticed.

use toml::{Table, Value as Toml};

/// What is wrong, and where in the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Mistake {
    pub field: String,
    pub message: String,
}

#[derive(Debug)]
pub struct Fields {
    table: Table,
    /// Where this table is in the file, such as `children[2]`.
    at: String,
    known: Vec<&'static str>,
}

pub fn parse_file(text: &str) -> Result<Fields, Mistake> {
    match text.parse::<Table>() {
        Ok(table) => Ok(Fields { table, at: String::new(), known: vec![] }),
        Err(error) => {
            let before = error.span().and_then(|span| text.get(..span.start));
            let line = before.map(|before| before.matches('\n').count() + 1);
            let field = line.map_or_else(String::new, |line| format!("line {line}"));
            Err(Mistake { field, message: error.message().to_owned() })
        }
    }
}

impl Fields {
    fn place(&self, name: &str) -> String {
        match (self.at.is_empty(), name.is_empty()) {
            (true, _) => name.into(),
            (_, true) => self.at.clone(),
            _ => format!("{}.{name}", self.at),
        }
    }

    pub fn wrong(&self, name: &str, message: impl Into<String>) -> Mistake {
        Mistake { field: self.place(name), message: message.into() }
    }

    /// Reads a value if it is there. `expected` finishes the sentence "expected ...".
    pub fn read<T>(
        &mut self,
        name: &'static str,
        expected: &str,
        read: impl FnOnce(&Toml) -> Option<T>,
    ) -> Result<Option<T>, Mistake> {
        self.known.push(name);
        let Some(value) = self.table.remove(name) else { return Ok(None) };
        read(&value).map(Some).ok_or_else(|| self.wrong(name, format!("expected {expected}")))
    }

    pub fn need<T>(&self, name: &str, value: Option<T>) -> Result<T, Mistake> {
        value.ok_or_else(|| self.wrong(name, "is missing"))
    }

    pub fn text(&mut self, name: &'static str) -> Result<Option<String>, Mistake> {
        self.read(name, "text in quotes", |value| value.as_str().map(str::to_owned))
    }

    /// A short name meant for people.
    pub fn label(&mut self, name: &'static str) -> Result<String, Mistake> {
        let text = self.text(name)?;
        let text = self.need(name, text)?;
        let fine =
            !text.trim().is_empty() && text.chars().count() <= 60 && !text.chars().any(char::is_control);
        if fine { Ok(text) } else { Err(self.wrong(name, "expected 1 to 60 letters on one line")) }
    }

    /// A short name meant for the app: small letters, digits, `_` and `-`.
    pub fn id(&mut self, name: &'static str) -> Result<String, Mistake> {
        let text = self.text(name)?;
        let text = self.need(name, text)?;
        let fine = (1..=40).contains(&text.len())
            && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'));
        if fine { Ok(text) } else { Err(self.wrong(name, "expected only small letters, digits, - and _")) }
    }

    pub fn flag(&mut self, name: &'static str) -> Result<bool, Mistake> {
        Ok(self.read(name, "true or false", Toml::as_bool)?.unwrap_or(false))
    }

    pub fn number(&mut self, name: &'static str, from: f64, to: f64) -> Result<Option<f64>, Mistake> {
        self.read(name, &format!("a number from {from} to {to}"), |value| {
            number(value).filter(|number| (from..=to).contains(number))
        })
    }

    /// One of a few words.
    pub fn choice<T: Copy>(&mut self, name: &'static str, words: &[(&str, T)]) -> Result<Option<T>, Mistake> {
        let all: Vec<_> = words.iter().map(|(word, _)| *word).collect();
        self.read(name, &format!("one of: {}", all.join(", ")), |value| {
            let text = value.as_str()?;
            words.iter().find(|(word, _)| *word == text).map(|(_, meaning)| *meaning)
        })
    }

    pub fn table(&mut self, name: &'static str) -> Result<Option<Self>, Mistake> {
        let at = self.place(name);
        let table = self.read(name, "a table, such as { a = 1 }", |value| value.as_table().cloned())?;
        Ok(table.map(|table| Self { table, at, known: vec![] }))
    }

    pub fn tables(&mut self, name: &'static str) -> Result<Vec<Self>, Mistake> {
        let list = self.read(name, "a list of tables", |value| {
            value.as_array()?.iter().map(|item| item.as_table().cloned()).collect::<Option<Vec<_>>>()
        })?;
        let at = self.place(name);
        let tables = list.unwrap_or_default().into_iter().enumerate();
        Ok(tables.map(|(index, table)| Self { table, at: format!("{at}[{index}]"), known: vec![] }).collect())
    }

    /// Call this last. Complains about anything that was not read.
    pub fn finish(self) -> Result<(), Mistake> {
        match self.table.keys().next() {
            None => Ok(()),
            Some(name) => {
                Err(self.wrong(name, format!("is not known here. Possible names: {}", self.known.join(", "))))
            }
        }
    }
}

pub fn number(value: &Toml) -> Option<f64> {
    match value {
        Toml::Integer(number) => Some(*number as f64),
        Toml::Float(number) => Some(*number).filter(|number| number.is_finite()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mistakes_name_the_place() {
        let mut file = parse_file("a = [{ b = 5 }, { b = 50, colour = 1 }]").unwrap();
        let mut second = file.tables("a").unwrap().pop().unwrap();
        let mistake = second.number("b", 0.0, 10.0).unwrap_err();
        assert_eq!(mistake.field, "a[1].b");
        assert_eq!(mistake.message, "expected a number from 0 to 10");
        let mistake = second.finish().unwrap_err();
        assert_eq!(mistake.field, "a[1].colour");
        assert!(mistake.message.contains("Possible names: b"));
    }

    #[test]
    fn broken_toml_names_the_line() {
        assert_eq!(parse_file("a = 1\nb = = 2\n").unwrap_err().field, "line 2");
    }
}
