//! SQLite Browser: a read-only SQLite database viewer and query console compiled to WebAssembly.
//!
//! The plugin demonstrates the Blitz WebAssembly surface: a theme-aware character grid,
//! Unicode text input, clipboard copy and paste, mouse selection and wheel scrolling, a native
//! file picker, and plugin-private storage for reopening the last database.
//!
//! It contains a small pure-Rust SQLite file reader. It reads the sqlite_master catalog and table
//! B-trees directly, including overflow pages, and supports simple read-only SELECT statements.

use std::{borrow::Cow, slice};

// Theme-relative color roles exposed by Blitz.
const BG: i32 = 0;
const FG: i32 = 1;
const MUTED: i32 = 2;
const ACCENT: i32 = 3;
const RED: i32 = 5;
const SURFACE: i32 = 9;
const SELECTION: i32 = 10;
const BORDER: i32 = 11;

const BOLD: i32 = 1;
const UNDERLINE: i32 = 2;

// Key codes delivered through `blitz_key`.
const KEY_UP: i32 = 1;
const KEY_DOWN: i32 = 2;
const KEY_LEFT: i32 = 3;
const KEY_RIGHT: i32 = 4;
const KEY_ENTER: i32 = 5;
const KEY_SPACE: i32 = 6;
const KEY_ESCAPE: i32 = 7;
const KEY_BACKSPACE: i32 = 8;
const KEY_DELETE: i32 = 9;
const KEY_TAB: i32 = 10;
const KEY_HOME: i32 = 11;
const KEY_END: i32 = 12;
const KEY_PAGE_UP: i32 = 13;
const KEY_PAGE_DOWN: i32 = 14;
const KEY_COPY: i32 = 15;

const MOUSE_CLICK: i32 = 1;
const MOUSE_WHEEL: i32 = 2;

const MAX_ROWS: usize = 2_000;
const MAX_DB_BYTES: usize = 8 * 1024 * 1024;
const MAX_STORAGE_BYTES: usize = 8 * 1024 * 1024;
const SCRATCH_BYTES: usize = 8 * 1024 * 1024;

#[link(wasm_import_module = "blitz")]
unsafe extern "C" {
    fn clear(bg: i32);
    fn set_cell(x: i32, y: i32, ch: i32, fg: i32, bg: i32);
    fn set_text(x: i32, y: i32, ptr: *const u8, len: i32, fg: i32, bg: i32);
    fn set_text_styled(x: i32, y: i32, ptr: *const u8, len: i32, fg: i32, bg: i32, style: i32);
    fn set_title(ptr: *const u8, len: i32);
    fn copy_text(ptr: *const u8, len: i32);
    fn pick_file(ptr: *const u8, len: i32);
    fn storage_len(ptr: *const u8, len: i32) -> i32;
    fn storage_read(path: *const u8, path_len: i32, offset: i32, ptr: *mut u8, len: i32) -> i32;
    fn storage_write(path: *const u8, path_len: i32, data: *const u8, data_len: i32) -> i32;
}

/// Static scratch space handed to host callbacks through `blitz_alloc`.
static mut SCRATCH: [u8; SCRATCH_BYTES] = [0; SCRATCH_BYTES];

/// Allocates the shared scratch area. The host writes one payload and immediately calls back
/// into the plugin, so a single reusable buffer is enough.
#[unsafe(no_mangle)]
pub extern "C" fn blitz_alloc(len: i32) -> i32 {
    if len < 0 || len as usize > SCRATCH_BYTES {
        return -1;
    }
    core::ptr::addr_of_mut!(SCRATCH) as usize as i32
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Blob(usize),
}

impl Value {
    fn display(&self) -> String {
        match self {
            Self::Null => "NULL".into(),
            Self::Int(value) => value.to_string(),
            Self::Float(value) => {
                if value.fract() == 0. && value.abs() < 1e15 {
                    format!("{value:.1}")
                } else {
                    format!("{value}")
                }
            }
            Self::Text(text) => text.replace(['\n', '\r', '\t'], " "),
            Self::Blob(len) => format!("<blob {len} bytes>"),
        }
    }

    fn as_number(&self) -> Option<f64> {
        match self {
            Self::Int(value) => Some(*value as f64),
            Self::Float(value) => Some(*value),
            Self::Text(text) => text.trim().parse().ok(),
            _ => None,
        }
    }

    fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (Self::Null, Self::Null) => Ordering::Equal,
            (Self::Null, _) => Ordering::Less,
            (_, Self::Null) => Ordering::Greater,
            (Self::Int(a), Self::Int(b)) => a.cmp(b),
            (Self::Float(a), Self::Float(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Self::Int(a), Self::Float(b)) => (*a as f64).partial_cmp(b).unwrap_or(Ordering::Equal),
            (Self::Float(a), Self::Int(b)) => {
                a.partial_cmp(&(*b as f64)).unwrap_or(Ordering::Equal)
            }
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            (Self::Blob(a), Self::Blob(b)) => a.cmp(b),
            _ => match (self.as_number(), other.as_number()) {
                (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
                _ => self.display().cmp(&other.display()),
            },
        }
    }

    fn equals(&self, other: &Self) -> bool {
        if self.is_null() || other.is_null() {
            return false;
        }
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::Blob(a), Self::Blob(b)) => a == b,
            _ => match (self.as_number(), other.as_number()) {
                (Some(a), Some(b)) => a == b,
                _ => self.display() == other.display(),
            },
        }
    }
}

#[derive(Clone)]
struct Table {
    name: String,
    root: u32,
    columns: Vec<String>,
    /// Column stored as NULL in records and aliased to the rowid, such as INTEGER PRIMARY KEY.
    rowid_alias: Option<usize>,
}

struct Db {
    bytes: Vec<u8>,
    page_size: usize,
    usable: usize,
    encoding: u32,
    tables: Vec<Table>,
}

impl Db {
    fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.len() < 100 || &bytes[..16] != b"SQLite format 3\0" {
            return Err("not a SQLite 3 database".into());
        }
        let raw = u16::from_be_bytes([bytes[16], bytes[17]]) as usize;
        let page_size = if raw == 1 { 65_536 } else { raw };
        if page_size < 512 || !page_size.is_power_of_two() {
            return Err("unsupported SQLite page size".into());
        }
        if bytes.len() < page_size {
            return Err("incomplete database header page".into());
        }
        let reserved = bytes[20] as usize;
        if page_size.saturating_sub(reserved) < 36 {
            return Err("invalid SQLite reserved space".into());
        }
        let encoding = u32::from_be_bytes([bytes[56], bytes[57], bytes[58], bytes[59]]);
        let encoding = if encoding == 0 { 1 } else { encoding };
        let mut db = Self {
            bytes,
            page_size,
            usable: page_size - reserved,
            encoding,
            tables: Vec::new(),
        };
        let master = db.read_table_root(1)?;
        for row in master {
            let kind = row.first().map(Value::display).unwrap_or_default();
            let name = row.get(1).map(Value::display).unwrap_or_default();
            let root = match row.get(3) {
                Some(Value::Int(root)) if *root > 0 => *root as u32,
                _ => continue,
            };
            let sql = row.get(4).map(Value::display).unwrap_or_default();
            if kind == "table" {
                let (columns, rowid_alias) = parse_columns(&sql);
                db.tables.push(Table {
                    name,
                    root,
                    columns,
                    rowid_alias,
                });
            }
        }
        Ok(db)
    }

    fn page(&self, page_no: u32) -> Result<&[u8], String> {
        if page_no == 0 {
            return Err("invalid page 0".into());
        }
        let start = (page_no as usize - 1)
            .checked_mul(self.page_size)
            .ok_or_else(|| "page offset overflow".to_owned())?;
        let end = start
            .checked_add(self.page_size)
            .ok_or_else(|| "page offset overflow".to_owned())?;
        self.bytes
            .get(start..end)
            .ok_or_else(|| format!("page {page_no} is outside the file"))
    }

    fn read_table_root(&self, root: u32) -> Result<Vec<Vec<Value>>, String> {
        let mut out = Vec::new();
        let mut serials = Vec::with_capacity(16);
        self.walk(root, root == 1, None, 0, &mut serials, &mut out)?;
        Ok(out)
    }

    fn read_table(&self, table: &Table) -> Result<Vec<Vec<Value>>, String> {
        let mut out = Vec::new();
        let mut serials = Vec::with_capacity(table.columns.len().max(16));
        self.walk(
            table.root,
            false,
            table.rowid_alias,
            0,
            &mut serials,
            &mut out,
        )?;
        Ok(out)
    }

    fn walk(
        &self,
        page_no: u32,
        master: bool,
        rowid_alias: Option<usize>,
        depth: usize,
        serials: &mut Vec<u64>,
        out: &mut Vec<Vec<Value>>,
    ) -> Result<(), String> {
        if depth > 64 {
            return Err("B-tree is too deep".into());
        }
        let page = self.page(page_no)?;
        let base = if master { 100 } else { 0 };
        if base + 8 > page.len() {
            return Err("truncated B-tree page".into());
        }
        let kind = page[base];
        let cell_count = u16::from_be_bytes([page[base + 3], page[base + 4]]) as usize;
        match kind {
            0x0D => {
                let pointers = base + 8;
                if pointers + cell_count * 2 > page.len() {
                    return Err("truncated cell pointer array".into());
                }
                for index in 0..cell_count {
                    let at = pointers + index * 2;
                    let cell = u16::from_be_bytes([page[at], page[at + 1]]) as usize;
                    if cell >= page.len() {
                        return Err("cell offset outside page".into());
                    }
                    let (rowid, payload) = self.table_leaf_payload(page_no, page, cell)?;
                    let mut record = decode_record(&payload, self.encoding, serials)?;
                    if let Some(column) = rowid_alias
                        && record.get(column).is_some_and(Value::is_null)
                        && let Some(slot) = record.get_mut(column)
                    {
                        *slot = Value::Int(rowid);
                    }
                    out.push(record);
                    if out.len() > MAX_ROWS {
                        return Ok(());
                    }
                }
            }
            0x05 => {
                let pointers = base + 12;
                if pointers + cell_count * 2 > page.len() {
                    return Err("truncated cell pointer array".into());
                }
                for index in 0..cell_count {
                    if out.len() > MAX_ROWS {
                        return Ok(());
                    }
                    let at = pointers + index * 2;
                    let cell = u16::from_be_bytes([page[at], page[at + 1]]) as usize;
                    let child = page
                        .get(cell..cell + 4)
                        .ok_or_else(|| "truncated interior cell".to_owned())?;
                    let child = u32::from_be_bytes([child[0], child[1], child[2], child[3]]);
                    self.walk(child, false, rowid_alias, depth + 1, serials, out)?;
                }
                if out.len() > MAX_ROWS {
                    return Ok(());
                }
                let right = base + 8;
                let right = page
                    .get(right..right + 4)
                    .ok_or_else(|| "truncated interior page".to_owned())?;
                let right = u32::from_be_bytes([right[0], right[1], right[2], right[3]]);
                self.walk(right, false, rowid_alias, depth + 1, serials, out)?;
            }
            _ => return Err(format!("unsupported table page type 0x{kind:02x}")),
        }
        Ok(())
    }

    fn table_leaf_payload<'a>(
        &self,
        page_no: u32,
        page: &'a [u8],
        cell: usize,
    ) -> Result<(i64, Cow<'a, [u8]>), String> {
        let (payload_len, n) = read_varint(page, cell)?;
        if payload_len > MAX_DB_BYTES as u64 {
            return Err("record is too large".into());
        }
        let payload_len = payload_len as usize;
        let (rowid, rowid_n) = read_varint(page, cell + n)?;
        let rowid = rowid as i64;
        let pos = cell + n + rowid_n;
        let max_local = self.usable.saturating_sub(35);
        let min_local = ((self.usable.saturating_sub(12)) * 32 / 255).saturating_sub(23);
        let local = if payload_len <= max_local {
            payload_len
        } else {
            let k = min_local + ((payload_len - min_local) % (self.usable - 4));
            if k > max_local { min_local } else { k }
        };
        let local = local.min(payload_len);
        let end = pos
            .checked_add(local)
            .ok_or_else(|| "cell offset overflow".to_owned())?;
        let local_slice = page
            .get(pos..end)
            .ok_or_else(|| "truncated record payload".to_owned())?;
        let mut remaining = payload_len - local;
        if remaining == 0 {
            return Ok((rowid, Cow::Borrowed(local_slice)));
        }
        let mut payload = Vec::with_capacity(payload_len);
        payload.extend_from_slice(local_slice);
        let next = page
            .get(end..end + 4)
            .ok_or_else(|| "truncated overflow pointer".to_owned())?;
        let mut next = u32::from_be_bytes([next[0], next[1], next[2], next[3]]);
        let mut guard = 0usize;
        while remaining > 0 {
            if next == 0 || guard > self.bytes.len() / self.page_size + 1 {
                return Err(format!("broken overflow chain on page {page_no}"));
            }
            let overflow = self.page(next)?;
            let take = (self.usable - 4).min(remaining);
            let body = overflow
                .get(4..4 + take)
                .ok_or_else(|| "truncated overflow page".to_owned())?;
            payload.extend_from_slice(body);
            remaining -= take;
            let pointer = overflow
                .get(0..4)
                .ok_or_else(|| "truncated overflow header".to_owned())?;
            next = u32::from_be_bytes([pointer[0], pointer[1], pointer[2], pointer[3]]);
            guard += 1;
        }
        Ok((rowid, Cow::Owned(payload)))
    }
}

fn read_varint(data: &[u8], at: usize) -> Result<(u64, usize), String> {
    let mut value = 0u64;
    for index in 0..8 {
        let byte = *data
            .get(at + index)
            .ok_or_else(|| "truncated varint".to_owned())?;
        value = (value << 7) | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Ok((value, index + 1));
        }
    }
    let byte = *data
        .get(at + 8)
        .ok_or_else(|| "truncated 9-byte varint".to_owned())?;
    Ok(((value << 8) | u64::from(byte), 9))
}

fn decode_record(
    payload: &[u8],
    encoding: u32,
    serials: &mut Vec<u64>,
) -> Result<Vec<Value>, String> {
    let (header_len, first) = read_varint(payload, 0)?;
    let header_len = header_len as usize;
    if header_len > payload.len() || header_len < first {
        return Err("invalid record header".into());
    }
    serials.clear();
    let mut at = first;
    while at < header_len {
        let (serial, n) = read_varint(payload, at)?;
        serials.push(serial);
        at += n;
    }
    let mut body = header_len;
    let mut values = Vec::with_capacity(serials.len());
    for &serial in serials.iter() {
        let (value, used) = decode_value(payload, body, serial, encoding)?;
        body += used;
        values.push(value);
    }
    Ok(values)
}

fn decode_value(
    payload: &[u8],
    at: usize,
    serial: u64,
    encoding: u32,
) -> Result<(Value, usize), String> {
    let take = |n: usize| -> Result<&[u8], String> {
        let end = at
            .checked_add(n)
            .ok_or_else(|| "truncated record value".to_owned())?;
        payload
            .get(at..end)
            .ok_or_else(|| "truncated record value".to_owned())
    };
    Ok(match serial {
        0 => (Value::Null, 0),
        1 => (Value::Int(i64::from(take(1)?[0] as i8)), 1),
        2 => {
            let b = take(2)?;
            (Value::Int(i64::from(i16::from_be_bytes([b[0], b[1]]))), 2)
        }
        3 => {
            let b = take(3)?;
            let mut value = (i64::from(b[0]) << 16) | (i64::from(b[1]) << 8) | i64::from(b[2]);
            if value & 0x80_0000 != 0 {
                value |= !0xff_ffff;
            }
            (Value::Int(value), 3)
        }
        4 => {
            let b = take(4)?;
            (
                Value::Int(i64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))),
                4,
            )
        }
        5 => {
            let b = take(6)?;
            let mut value = 0i64;
            for &byte in b {
                value = (value << 8) | i64::from(byte);
            }
            if value & 0x80_0000_0000 != 0 {
                value |= !0xff_ffff_ffff;
            }
            (Value::Int(value), 6)
        }
        6 => {
            let b = take(8)?;
            let mut value = 0i64;
            for &byte in b {
                value = (value << 8) | i64::from(byte);
            }
            (Value::Int(value), 8)
        }
        7 => {
            let b = take(8)?;
            let value = f64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
            (Value::Float(value), 8)
        }
        8 => (Value::Int(0), 0),
        9 => (Value::Int(1), 0),
        10 | 11 => (Value::Null, 0),
        n if n >= 12 => {
            let len_u64 = if n % 2 == 0 {
                (n - 12) / 2
            } else {
                (n - 13) / 2
            };
            if len_u64 > payload.len() as u64 {
                return Err("truncated record value".into());
            }
            let len = len_u64 as usize;
            let bytes = take(len)?;
            if n % 2 == 0 {
                (Value::Blob(len), len)
            } else {
                let text = decode_text(bytes, encoding);
                (Value::Text(text), len)
            }
        }
        _ => (Value::Null, 0),
    })
}

fn decode_text(bytes: &[u8], encoding: u32) -> String {
    match encoding {
        2 | 3 => {
            let little = encoding == 2;
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    if little {
                        u16::from_le_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_be_bytes([pair[0], pair[1]])
                    }
                })
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Extracts column names and the INTEGER PRIMARY KEY rowid alias from CREATE TABLE.
fn parse_columns(sql: &str) -> (Vec<String>, Option<usize>) {
    let mut in_body = false;
    let mut quote = None;
    let mut depth = 0i32;
    let mut current = String::new();
    let mut parts = Vec::new();
    for ch in sql.chars() {
        if !in_body {
            if ch == '(' {
                in_body = true;
                depth = 1;
            }
            continue;
        }
        if let Some(q) = quote {
            current.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => {
                quote = Some(ch);
                current.push(ch);
            }
            '[' => {
                quote = Some(']');
                current.push(ch);
            }
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    if !current.trim().is_empty() {
                        parts.push(current.trim().to_owned());
                    }
                    break;
                }
                current.push(ch);
            }
            ',' if depth == 1 => {
                if !current.trim().is_empty() {
                    parts.push(current.trim().to_owned());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    let mut columns = Vec::new();
    let mut rowid_alias = None;
    for part in parts {
        let lower = part.to_ascii_lowercase();
        if ["constraint", "primary", "foreign", "unique", "check"]
            .iter()
            .any(|word| lower.starts_with(word))
        {
            continue;
        }
        let name = if let Some(rest) = part.strip_prefix('"') {
            rest.split('"').next().unwrap_or(rest).to_owned()
        } else if let Some(rest) = part.strip_prefix('`') {
            rest.split('`').next().unwrap_or(rest).to_owned()
        } else if let Some(rest) = part.strip_prefix('[') {
            rest.split(']').next().unwrap_or(rest).to_owned()
        } else {
            part.split(|c: char| c.is_whitespace() || c == '(')
                .next()
                .unwrap_or("")
                .to_owned()
        };
        if !name.is_empty() {
            if lower.contains("integer") && lower.contains("primary") && lower.contains("key") {
                rowid_alias = Some(columns.len());
            }
            columns.push(name);
        }
    }
    (columns, rowid_alias)
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Str(String),
    Num(f64),
    Sym(char),
    Op(String),
}

fn tokenize(sql: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '-' && chars.get(i + 1) == Some(&'-') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if ch == '\'' {
            i += 1;
            let mut text = String::new();
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        text.push('\'');
                        i += 2;
                    } else {
                        i += 1;
                        closed = true;
                        break;
                    }
                } else {
                    text.push(chars[i]);
                    i += 1;
                }
            }
            if !closed {
                return Err("unterminated string literal".into());
            }
            out.push(Tok::Str(text));
            continue;
        }
        if matches!(ch, '"' | '`' | '[') {
            let close = if ch == '[' { ']' } else { ch };
            i += 1;
            let mut text = String::new();
            while i < chars.len() {
                if chars[i] == close {
                    if close != ']' && chars.get(i + 1) == Some(&close) {
                        text.push(close);
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                text.push(chars[i]);
                i += 1;
            }
            out.push(Tok::Word(text));
            continue;
        }
        if ch.is_ascii_digit()
            || (ch == '-' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()))
        {
            let start = i;
            if ch == '-' {
                i += 1;
            }
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            let value: f64 = text
                .parse()
                .map_err(|_| format!("invalid number `{text}`"))?;
            out.push(Tok::Num(value));
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Tok::Word(chars[start..i].iter().collect()));
            continue;
        }
        if "(),;.*".contains(ch) {
            out.push(Tok::Sym(ch));
            i += 1;
            continue;
        }
        if "=<>!".contains(ch) {
            let mut op = ch.to_string();
            i += 1;
            if i < chars.len() && "=>".contains(chars[i]) {
                op.push(chars[i]);
                i += 1;
            }
            out.push(Tok::Op(op));
            continue;
        }
        if ch == '-' {
            out.push(Tok::Op("-".into()));
            i += 1;
            continue;
        }
        return Err(format!("unexpected character `{ch}`"));
    }
    Ok(out)
}

fn word(tok: Option<&Tok>) -> Option<String> {
    match tok {
        Some(Tok::Word(w)) => Some(w.clone()),
        _ => None,
    }
}

fn is_word(tok: Option<&Tok>, wanted: &str) -> bool {
    word(tok).is_some_and(|w| w.eq_ignore_ascii_case(wanted))
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Like,
    IsNull,
    IsNotNull,
}

struct SelectQuery {
    table: usize,
    projection: Projection,
    where_clause: Option<(usize, Op, Value)>,
    order: Option<(usize, bool)>,
    limit: Option<usize>,
    offset: usize,
}

enum Projection {
    All,
    Columns(Vec<usize>),
    Count,
}

enum RawProjection {
    All,
    Count,
    Names(Vec<String>),
}

fn parse_select(sql: &str, db: &Db) -> Result<SelectQuery, String> {
    let tokens = tokenize(sql)?;
    let mut at = 0usize;
    let next = |at: &mut usize| -> Result<Tok, String> {
        let tok = tokens
            .get(*at)
            .cloned()
            .ok_or_else(|| "unexpected end of query".to_owned())?;
        *at += 1;
        Ok(tok)
    };
    if !is_word(tokens.get(at), "select") {
        return Err("only SELECT queries are supported".into());
    }
    at += 1;

    let raw_projection = if matches!(tokens.get(at), Some(Tok::Sym('*'))) {
        at += 1;
        RawProjection::All
    } else if is_word(tokens.get(at), "count") && matches!(tokens.get(at + 1), Some(Tok::Sym('(')))
    {
        at += 2;
        if !matches!(tokens.get(at), Some(Tok::Sym('*'))) {
            return Err("only count(*) is supported".into());
        }
        at += 1;
        if !matches!(tokens.get(at), Some(Tok::Sym(')'))) {
            return Err("expected `)` after count(*".into());
        }
        at += 1;
        RawProjection::Count
    } else {
        let mut names = Vec::new();
        loop {
            match next(&mut at)? {
                Tok::Word(name) => names.push(name),
                Tok::Sym('*') => return Err("`*` cannot be combined with other columns".into()),
                _ => return Err("expected a column name".into()),
            }
            match tokens.get(at) {
                Some(Tok::Sym(',')) => at += 1,
                _ => break,
            }
        }
        RawProjection::Names(names)
    };

    if !is_word(tokens.get(at), "from") {
        return Err("expected FROM after the column list".into());
    }
    at += 1;
    let table_name = match next(&mut at)? {
        Tok::Word(name) => name,
        _ => return Err("expected a table name after FROM".into()),
    };
    let table = db
        .tables
        .iter()
        .position(|t| t.name.eq_ignore_ascii_case(&table_name))
        .ok_or_else(|| format!("no such table: {table_name}"))?;
    let table_columns = &db.tables[table].columns;
    let column_index = |name: &str| -> Result<usize, String> {
        table_columns
            .iter()
            .position(|col| col.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("no such column: {name}"))
    };

    let projection = match raw_projection {
        RawProjection::All => Projection::All,
        RawProjection::Count => Projection::Count,
        RawProjection::Names(names) => {
            let mut indices = Vec::new();
            for name in names {
                indices.push(column_index(&name)?);
            }
            Projection::Columns(indices)
        }
    };

    let mut where_clause = None;
    let mut order = None;
    let mut limit = None;
    let mut offset = 0usize;
    while at < tokens.len() {
        if matches!(tokens.get(at), Some(Tok::Sym(';'))) {
            at += 1;
            continue;
        }
        if is_word(tokens.get(at), "where") {
            at += 1;
            let name = match next(&mut at)? {
                Tok::Word(name) => name,
                _ => return Err("expected a column after WHERE".into()),
            };
            let col = column_index(&name)?;
            let op = match next(&mut at)? {
                Tok::Op(op) => match op.as_str() {
                    "=" => Op::Eq,
                    "!=" | "<>" => Op::Ne,
                    "<" => Op::Lt,
                    "<=" => Op::Le,
                    ">" => Op::Gt,
                    ">=" => Op::Ge,
                    other => return Err(format!("unsupported operator `{other}`")),
                },
                Tok::Word(w) if w.eq_ignore_ascii_case("like") => Op::Like,
                Tok::Word(w) if w.eq_ignore_ascii_case("is") => {
                    let not = is_word(tokens.get(at), "not");
                    if not {
                        at += 1;
                    }
                    if !is_word(tokens.get(at), "null") {
                        return Err("expected NULL after IS".into());
                    }
                    at += 1;
                    where_clause = Some((
                        col,
                        if not { Op::IsNotNull } else { Op::IsNull },
                        Value::Null,
                    ));
                    continue;
                }
                _ => return Err("expected a comparison operator".into()),
            };
            let value = match next(&mut at)? {
                Tok::Str(text) => Value::Text(text),
                Tok::Num(number) => Value::Float(number),
                Tok::Word(w) if w.eq_ignore_ascii_case("null") => Value::Null,
                Tok::Word(w) => Value::Text(w),
                _ => return Err("expected a comparison value".into()),
            };
            where_clause = Some((col, op, value));
            continue;
        }
        if is_word(tokens.get(at), "order") && is_word(tokens.get(at + 1), "by") {
            at += 2;
            let name = match next(&mut at)? {
                Tok::Word(name) => name,
                _ => return Err("expected a column after ORDER BY".into()),
            };
            let col = column_index(&name)?;
            let mut desc = false;
            if is_word(tokens.get(at), "desc") {
                desc = true;
                at += 1;
            } else if is_word(tokens.get(at), "asc") {
                at += 1;
            }
            order = Some((col, desc));
            continue;
        }
        if is_word(tokens.get(at), "limit") {
            at += 1;
            match next(&mut at)? {
                Tok::Num(number) if number >= 0. => limit = Some(number as usize),
                _ => return Err("LIMIT expects a non-negative number".into()),
            }
            continue;
        }
        if is_word(tokens.get(at), "offset") {
            at += 1;
            match next(&mut at)? {
                Tok::Num(number) if number >= 0. => offset = number as usize,
                _ => return Err("OFFSET expects a non-negative number".into()),
            }
            continue;
        }
        return Err(format!(
            "unsupported clause `{}`",
            match tokens.get(at) {
                Some(Tok::Word(w)) => w.clone(),
                Some(Tok::Sym(c)) => c.to_string(),
                Some(Tok::Op(o)) => o.clone(),
                _ => "?".into(),
            }
        ));
    }
    let _ = next;
    Ok(SelectQuery {
        table,
        projection,
        where_clause,
        order,
        limit,
        offset,
    })
}

fn like_matches(text: &str, pattern: &str) -> bool {
    let text: Vec<char> = text.to_lowercase().chars().collect();
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == '_' || pattern[pi] == text[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < pattern.len() && pattern[pi] == '%' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '%' {
        pi += 1;
    }
    pi == pattern.len()
}

fn matches(row: &[Value], clause: &(usize, Op, Value)) -> bool {
    let (col, op, wanted) = clause;
    let Some(value) = row.get(*col) else {
        return false;
    };
    match op {
        Op::IsNull => value.is_null(),
        Op::IsNotNull => !value.is_null(),
        Op::Like => {
            !value.is_null()
                && !wanted.is_null()
                && like_matches(&value.display(), &wanted.display())
        }
        Op::Eq => value.equals(wanted),
        Op::Ne => !value.is_null() && !wanted.is_null() && !value.equals(wanted),
        Op::Lt => !value.is_null() && !wanted.is_null() && value.compare(wanted).is_lt(),
        Op::Le => !value.is_null() && !wanted.is_null() && value.compare(wanted).is_le(),
        Op::Gt => !value.is_null() && !wanted.is_null() && value.compare(wanted).is_gt(),
        Op::Ge => !value.is_null() && !wanted.is_null() && value.compare(wanted).is_ge(),
    }
}

type QueryResult = Result<(Vec<String>, Vec<Vec<Value>>, bool), String>;

fn execute_query(sql: &str, db: &Db) -> QueryResult {
    let query = parse_select(sql, db)?;
    let table = &db.tables[query.table];
    let mut rows = db.read_table(table)?;
    let read_truncated = rows.len() > MAX_ROWS;
    if let Some(clause) = &query.where_clause {
        rows.retain(|row| matches(row, clause));
    }
    if matches!(query.projection, Projection::Count) {
        return Ok((
            vec!["count(*)".into()],
            vec![vec![Value::Int(rows.len() as i64)]],
            read_truncated,
        ));
    }
    if let Some((col, desc)) = query.order {
        rows.sort_by(|a, b| {
            let left = a.get(col).unwrap_or(&Value::Null);
            let right = b.get(col).unwrap_or(&Value::Null);
            if desc {
                right.compare(left)
            } else {
                left.compare(right)
            }
        });
    }
    let offset = query.offset.min(rows.len());
    let available = rows.len() - offset;
    let truncated = read_truncated
        || (available > MAX_ROWS && query.limit.is_none_or(|limit| limit > MAX_ROWS));
    let mut rows: Vec<Vec<Value>> = rows.into_iter().skip(offset).take(MAX_ROWS).collect();
    if let Some(limit) = query.limit {
        rows.truncate(limit);
    }
    let columns = match &query.projection {
        Projection::All => table.columns.clone(),
        Projection::Columns(indices) => indices
            .iter()
            .map(|&index| {
                table
                    .columns
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| format!("column {}", index + 1))
            })
            .collect(),
        Projection::Count => unreachable!(),
    };
    let rows = match &query.projection {
        Projection::All => rows,
        Projection::Columns(indices) => rows
            .into_iter()
            .map(|row| {
                indices
                    .iter()
                    .map(|&index| row.get(index).cloned().unwrap_or(Value::Null))
                    .collect()
            })
            .collect::<Vec<Vec<Value>>>(),
        Projection::Count => unreachable!(),
    };
    Ok((columns, rows, truncated))
}

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Tables,
    Rows,
    Query,
}

struct ResultSet {
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
    truncated: bool,
}

struct State {
    cols: i32,
    rows: i32,
    db: Option<Db>,
    name: String,
    selected_table: usize,
    table_scroll: usize,
    focus: Focus,
    browse: ResultSet,
    query_result: Option<ResultSet>,
    row_scroll: usize,
    selected_row: usize,
    selected_col: usize,
    query: String,
    cursor: usize,
    status: String,
    error: bool,
}

impl State {
    const fn new() -> Self {
        Self {
            cols: 80,
            rows: 24,
            db: None,
            name: String::new(),
            selected_table: 0,
            table_scroll: 0,
            focus: Focus::Tables,
            browse: ResultSet {
                columns: Vec::new(),
                rows: Vec::new(),
                truncated: false,
            },
            query_result: None,
            row_scroll: 0,
            selected_row: 0,
            selected_col: 0,
            query: String::new(),
            cursor: 0,
            status: String::new(),
            error: false,
        }
    }
}

static mut STATE: Option<State> = None;

fn state() -> &'static mut State {
    unsafe {
        let slot = core::ptr::addr_of_mut!(STATE);
        (*slot).get_or_insert_with(State::new)
    }
}

fn storage_read_all(path: &str) -> Option<Vec<u8>> {
    let len = unsafe { storage_len(path.as_ptr(), path.len() as i32) };
    if len < 0 {
        return None;
    }
    let len = len as usize;
    if len > MAX_STORAGE_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(len);
    let read = unsafe {
        storage_read(
            path.as_ptr(),
            path.len() as i32,
            0,
            bytes.as_mut_ptr(),
            len as i32,
        )
    };
    if read < 0 || read as usize != len {
        return None;
    }
    // SAFETY: `storage_read` initialized exactly `len` bytes in `bytes`'s spare capacity.
    unsafe { bytes.set_len(len) };
    Some(bytes)
}

fn storage_write_all(path: &str, data: &[u8]) -> bool {
    if data.len() > MAX_STORAGE_BYTES {
        return false;
    }
    unsafe {
        storage_write(
            path.as_ptr(),
            path.len() as i32,
            data.as_ptr(),
            data.len() as i32,
        ) >= 0
    }
}

fn request_file_picker() {
    let extensions = "db,sqlite,sqlite3";
    unsafe { pick_file(extensions.as_ptr(), extensions.len() as i32) };
}

fn open_database(name: String, bytes: Vec<u8>, persist: bool) -> bool {
    match Db::parse(bytes) {
        Ok(db) => {
            if persist && db.bytes.len() <= MAX_STORAGE_BYTES {
                storage_write_all("last.db", &db.bytes);
                storage_write_all("last.name", name.as_bytes());
            }
            let s = state();
            s.db = Some(db);
            s.name = name;
            s.selected_table = 0;
            s.table_scroll = 0;
            s.query_result = None;
            s.query.clear();
            s.cursor = 0;
            s.focus = Focus::Tables;
            s.error = false;
            s.status.clear();
            s.load_selected_table();
            true
        }
        Err(message) => {
            let s = state();
            s.error = true;
            s.status = format!("Could not open {name}: {message}");
            false
        }
    }
}

impl State {
    fn table_count(&self) -> usize {
        self.db.as_ref().map_or(0, |db| db.tables.len())
    }

    fn load_selected_table(&mut self) {
        let Some(db) = &self.db else {
            return;
        };
        let Some(table) = db.tables.get(self.selected_table) else {
            self.browse = ResultSet {
                columns: Vec::new(),
                rows: Vec::new(),
                truncated: false,
            };
            return;
        };
        match db.read_table(table) {
            Ok(mut rows) => {
                let truncated = rows.len() > MAX_ROWS;
                rows.truncate(MAX_ROWS);
                self.browse = ResultSet {
                    columns: table.columns.clone(),
                    rows,
                    truncated,
                };
                self.row_scroll = 0;
                self.selected_row = 0;
                self.selected_col = 0;
                self.error = false;
                self.status = format!(
                    "{} · {} rows{}",
                    table.name,
                    self.browse.rows.len(),
                    if truncated { " (first 2,000)" } else { "" }
                );
            }
            Err(message) => {
                self.browse = ResultSet {
                    columns: Vec::new(),
                    rows: Vec::new(),
                    truncated: false,
                };
                self.error = true;
                self.status = message;
            }
        }
    }

    fn active(&self) -> &ResultSet {
        self.query_result.as_ref().unwrap_or(&self.browse)
    }

    fn set_status(&mut self, message: impl Into<String>, error: bool) {
        self.status = message.into();
        self.error = error;
    }

    fn select_table(&mut self, index: usize) {
        if self.table_count() == 0 {
            return;
        }
        let index = index.min(self.table_count() - 1);
        if self.selected_table != index || self.query_result.is_some() {
            self.selected_table = index;
            self.query_result = None;
            self.load_selected_table();
        }
    }

    fn run_query(&mut self) {
        let sql = self.query.trim().to_owned();
        if sql.is_empty() {
            self.set_status(
                "Type a SELECT statement, for example: SELECT * FROM users",
                false,
            );
            return;
        }
        let Some(db) = &self.db else {
            self.set_status("Open a database first", true);
            return;
        };
        match execute_query(&sql, db) {
            Ok((columns, rows, truncated)) => {
                let count = rows.len();
                self.query_result = Some(ResultSet {
                    columns,
                    rows,
                    truncated,
                });
                self.row_scroll = 0;
                self.selected_row = 0;
                self.selected_col = 0;
                self.focus = Focus::Rows;
                self.set_status(
                    format!(
                        "Query returned {count} row{}{}",
                        if count == 1 { "" } else { "s" },
                        if truncated { " (truncated)" } else { "" }
                    ),
                    false,
                );
            }
            Err(message) => self.set_status(format!("SQL error: {message}"), true),
        }
    }

    fn copy_selected(&mut self) {
        let result = self.active();
        let value = result
            .rows
            .get(self.selected_row)
            .and_then(|row| row.get(self.selected_col))
            .map(Value::display);
        match value {
            Some(text) if !text.is_empty() => {
                unsafe { copy_text(text.as_ptr(), text.len() as i32) };
                self.set_status(format!("Copied: {}", short(&text, 40)), false);
            }
            _ => self.set_status("Nothing selected to copy", false),
        }
    }

    fn clamp_row_scroll(&mut self, visible: usize) {
        let len = self.active().rows.len();
        let max = len.saturating_sub(visible);
        if self.selected_row >= len {
            self.selected_row = len.saturating_sub(1);
        }
        if self.selected_row < self.row_scroll {
            self.row_scroll = self.selected_row;
        } else if self.selected_row >= self.row_scroll + visible {
            self.row_scroll = self.selected_row + 1 - visible;
        }
        self.row_scroll = self.row_scroll.min(max);
    }

    fn key(&mut self, code: i32) {
        if self.db.is_none() {
            if code == 111 || code == KEY_ENTER {
                request_file_picker();
            }
            return;
        }
        match self.focus {
            Focus::Query => match code {
                KEY_ENTER => self.run_query(),
                KEY_ESCAPE => self.focus = Focus::Rows,
                KEY_BACKSPACE => {
                    if self.cursor > 0 {
                        let prev = self.query[..self.cursor]
                            .char_indices()
                            .next_back()
                            .map_or(0, |(index, _)| index);
                        self.query.replace_range(prev..self.cursor, "");
                        self.cursor = prev;
                    }
                }
                KEY_DELETE => {
                    if self.cursor < self.query.len() {
                        let next = self.query[self.cursor..]
                            .char_indices()
                            .nth(1)
                            .map_or(self.query.len(), |(index, _)| self.cursor + index);
                        self.query.replace_range(self.cursor..next, "");
                    }
                }
                KEY_LEFT => {
                    if self.cursor > 0 {
                        self.cursor = self.query[..self.cursor]
                            .char_indices()
                            .next_back()
                            .map_or(0, |(index, _)| index);
                    }
                }
                KEY_RIGHT => {
                    if self.cursor < self.query.len() {
                        self.cursor = self.query[self.cursor..]
                            .char_indices()
                            .nth(1)
                            .map_or(self.query.len(), |(index, _)| self.cursor + index);
                    }
                }
                KEY_HOME => self.cursor = 0,
                KEY_END => self.cursor = self.query.len(),
                KEY_TAB => {
                    self.focus = Focus::Tables;
                    self.query_result = None;
                    self.load_selected_table();
                }
                _ => {}
            },
            Focus::Tables => match code {
                KEY_UP => self.select_table(self.selected_table.saturating_sub(1)),
                KEY_DOWN => self.select_table(
                    (self.selected_table + 1).min(self.table_count().saturating_sub(1)),
                ),
                KEY_HOME => self.select_table(0),
                KEY_END => self.select_table(self.table_count().saturating_sub(1)),
                KEY_ENTER => self.focus = Focus::Rows,
                KEY_TAB => self.focus = Focus::Rows,
                KEY_COPY => self.copy_selected(),
                _ => {}
            },
            Focus::Rows => match code {
                KEY_UP => {
                    self.selected_row = self.selected_row.saturating_sub(1);
                }
                KEY_DOWN => {
                    let max = self.active().rows.len().saturating_sub(1);
                    self.selected_row = (self.selected_row + 1).min(max);
                }
                KEY_LEFT => self.selected_col = self.selected_col.saturating_sub(1),
                KEY_RIGHT => {
                    let max = self.active().columns.len().saturating_sub(1);
                    self.selected_col = (self.selected_col + 1).min(max);
                }
                KEY_HOME => {
                    self.selected_row = 0;
                    self.row_scroll = 0;
                }
                KEY_END => self.selected_row = self.active().rows.len().saturating_sub(1),
                KEY_PAGE_UP => self.selected_row = self.selected_row.saturating_sub(10),
                KEY_PAGE_DOWN => {
                    let max = self.active().rows.len().saturating_sub(1);
                    self.selected_row = (self.selected_row + 10).min(max);
                }
                KEY_TAB => self.focus = Focus::Query,
                KEY_ESCAPE => {
                    if self.query_result.is_some() {
                        self.query_result = None;
                        self.load_selected_table();
                    }
                }
                KEY_COPY => self.copy_selected(),
                KEY_SPACE => self.copy_selected(),
                _ => {}
            },
        }
    }

    fn text(&mut self, text: &str) {
        if self.db.is_none() {
            if text.eq_ignore_ascii_case("o") {
                request_file_picker();
            }
            return;
        }
        if self.focus == Focus::Query {
            self.query.insert_str(self.cursor, text);
            self.cursor += text.len();
            return;
        }
        for ch in text.chars() {
            match ch {
                '/' | 'q' | 'Q' => {
                    self.focus = Focus::Query;
                    self.cursor = self.query.len();
                    if ch == '/' {
                        self.query.clear();
                        self.cursor = 0;
                        self.query_result = None;
                    }
                    return;
                }
                'o' | 'O' => {
                    request_file_picker();
                    return;
                }
                'c' | 'C' => {
                    self.copy_selected();
                    return;
                }
                't' | 'T' => {
                    self.focus = match self.focus {
                        Focus::Tables => Focus::Rows,
                        Focus::Rows => Focus::Query,
                        Focus::Query => Focus::Tables,
                    };
                    return;
                }
                'r' | 'R' => {
                    self.query_result = None;
                    self.load_selected_table();
                    return;
                }
                '1'..='9' => {
                    let index = (ch as u8 - b'1') as usize;
                    self.select_table(index);
                    return;
                }
                ' ' => {
                    self.copy_selected();
                    return;
                }
                _ => {}
            }
        }
    }

    fn paste(&mut self, text: &str) {
        if self.db.is_none() {
            return;
        }
        let clean = text.replace(['\r', '\n'], " ");
        if self.focus != Focus::Query {
            self.focus = Focus::Query;
            self.query.clear();
            self.cursor = 0;
            self.query_result = None;
        }
        self.query.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    fn mouse(&mut self, kind: i32, x: i32, y: i32, button: i32) {
        if kind == MOUSE_WHEEL {
            if self.db.is_none() {
                return;
            }
            let (sidebar, _, body_h) = self.layout_parts();
            if x >= 0 && x < sidebar {
                let table_rows = (body_h - 1).max(1) as usize;
                let max = self.table_count().saturating_sub(table_rows);
                if button == 1 {
                    self.table_scroll = self.table_scroll.saturating_sub(3).min(max);
                } else {
                    self.table_scroll = (self.table_scroll + 3).min(max);
                }
                return;
            }
            let visible = body_h.saturating_sub(3).max(1) as usize;
            let max = self.active().rows.len().saturating_sub(visible);
            if button == 1 {
                self.row_scroll = self.row_scroll.saturating_sub(3).min(max);
                self.selected_row = self.row_scroll;
            } else {
                self.row_scroll = (self.row_scroll + 3).min(max);
                self.selected_row = self
                    .row_scroll
                    .min(self.active().rows.len().saturating_sub(1));
            }
            return;
        }
        if kind != MOUSE_CLICK {
            return;
        }
        if self.db.is_none() {
            if self.button_y() == y {
                request_file_picker();
            }
            return;
        }
        let (sidebar, body_top, body_h) = self.layout_parts();
        let query_y = self.rows - 1;
        if y == query_y {
            self.focus = Focus::Query;
            self.cursor = self.query.len();
            return;
        }
        if y < body_top {
            if y == 1 {
                // Action bar shortcuts: [o] Open (2..=9), [/] Query (11..=19), [c] Copy (21..=28).
                if (2..=9).contains(&x) {
                    request_file_picker();
                } else if (11..=19).contains(&x) {
                    self.focus = Focus::Query;
                    self.cursor = self.query.len();
                } else if (21..=28).contains(&x) {
                    self.copy_selected();
                }
            }
            return;
        }
        if x < sidebar {
            self.focus = Focus::Tables;
            let table_top = body_top + 1;
            if y >= table_top {
                let index = self.table_scroll + (y - table_top) as usize;
                if index < self.table_count() {
                    self.select_table(index);
                }
            }
            return;
        }
        if x <= sidebar || y >= body_top + body_h {
            self.focus = Focus::Rows;
            return;
        }
        let row_y = y - (body_top + 3);
        if row_y >= 0 {
            let row = self.row_scroll + row_y as usize;
            if row < self.active().rows.len() {
                self.focus = Focus::Rows;
                self.selected_row = row;
                let cols = self.active().columns.len().max(1);
                let width = (self.cols - sidebar - 1).max(1);
                let col = ((x - sidebar - 1) * cols as i32 / width).clamp(0, cols as i32 - 1);
                self.selected_col = col as usize;
            }
        }
    }

    fn sidebar_width(&self) -> i32 {
        (self.cols / 4)
            .clamp(16, 30)
            .min(self.cols.saturating_sub(12).max(1))
    }

    fn body_top(&self) -> i32 {
        3
    }

    fn body_height(&self) -> (i32, i32) {
        let top = self.body_top();
        let bottom = self.rows - 2;
        (top, (bottom - top).max(1))
    }

    fn layout_parts(&self) -> (i32, i32, i32) {
        let (top, height) = self.body_height();
        (self.sidebar_width(), top, height)
    }

    fn button_y(&self) -> i32 {
        (self.rows / 2).clamp(6, (self.rows - 4).max(3))
    }

    fn draw(&mut self) {
        unsafe { clear(BG) };
        let (cols, rows) = (self.cols, self.rows);
        let title = " SQLite Browser";
        unsafe { set_title(title.as_ptr(), title.len() as i32) };

        // Ribbon.
        fill(0, 0, cols, 1, ' ', FG, SURFACE);
        draw(1, 0, "SQLite Browser", ACCENT, SURFACE, BOLD);
        let name = if self.db.is_some() {
            self.name.clone()
        } else {
            "no database".into()
        };
        let info = format!(
            "{} · {} tables",
            short(&name, (cols / 3).max(8) as usize),
            self.table_count()
        );
        let info_x = (cols - info.chars().count() as i32 - 1).max(1);
        if info_x > 22 {
            draw(info_x, 0, &info, MUTED, SURFACE, 0);
        }
        if cols > 30 {
            draw(2, 1, "[o] Open", MUTED, BG, 0);
            draw(11, 1, "[/] Query", MUTED, BG, 0);
            draw(21, 1, "[c] Copy", MUTED, BG, 0);
            let hint =
                "Tab focus · ↑↓ select · PgUp/PgDn scroll · Ctrl+C copies · Esc clears query";
            if hint.chars().count() as i32 + 33 < cols {
                let x = cols - hint.chars().count() as i32 - 1;
                draw(x, 1, hint, MUTED, BG, 0);
            }
        }
        rule(2, cols);

        if self.db.is_none() {
            self.draw_welcome();
            self.draw_query_bar();
            return;
        }

        let (sidebar, body_top, body_h) = self.layout_parts();
        let query_y = rows - 1;
        // Sidebar.
        for y in body_top..body_top + body_h {
            unsafe { set_cell(sidebar, y, '│' as i32, BORDER, BG) };
        }
        draw(1, body_top, "Tables", ACCENT, BG, BOLD);
        let table_rows = (body_h - 1).max(1) as usize;
        if self.selected_table < self.table_scroll {
            self.table_scroll = self.selected_table;
        } else if self.selected_table >= self.table_scroll + table_rows {
            self.table_scroll = self.selected_table + 1 - table_rows;
        }
        if let Some(db) = &self.db {
            for (index, table) in db
                .tables
                .iter()
                .enumerate()
                .skip(self.table_scroll)
                .take(table_rows)
            {
                let y = body_top + 1 + (index - self.table_scroll) as i32;
                let selected = index == self.selected_table;
                let bg = if selected { SELECTION } else { BG };
                let fg = if selected {
                    ACCENT
                } else if self.focus == Focus::Tables {
                    FG
                } else {
                    MUTED
                };
                fill(0, y, sidebar, 1, ' ', fg, bg);
                let label = format!(
                    " {} {}",
                    if selected { "▸" } else { " " },
                    short(&table.name, (sidebar - 3).max(1) as usize)
                );
                draw(0, y, &label, fg, bg, if selected { BOLD } else { 0 });
            }
            if db.tables.is_empty() {
                draw(1, body_top + 1, "(no tables)", MUTED, BG, 0);
            }
        }

        // Main table view.
        let main_x = sidebar + 2;
        let main_w = (cols - main_x - 1).max(1);
        let active_cols = self.active().columns.clone();
        let active_rows_len = self.active().rows.len();
        let truncated = self.active().truncated;
        let heading = if let Some(table) = self
            .db
            .as_ref()
            .and_then(|db| db.tables.get(self.selected_table))
        {
            if self.query_result.is_some() {
                format!("Query result · {} rows", active_rows_len)
            } else {
                format!(
                    "{} · {} rows{}",
                    table.name,
                    active_rows_len,
                    if truncated { " (first 2,000)" } else { "" }
                )
            }
        } else {
            "Query result".into()
        };
        draw(main_x, body_top, &heading, ACCENT, BG, BOLD);
        if self.focus == Focus::Rows {
            let hint = "[Tab] SQL query";
            let x = (cols - hint.len() as i32 - 1).max(main_x);
            if x > main_x + heading.len() as i32 + 2 {
                draw(x, body_top, hint, MUTED, BG, 0);
            }
        }

        // Column widths proportional to the column count, with a minimum.
        let ncols = active_cols.len().max(1);
        let gap = if main_w > ncols as i32 * 4 { 2 } else { 1 };
        let usable = (main_w - gap * (ncols as i32 - 1)).max(ncols as i32);
        let base_width = (usable / ncols as i32).max(1);
        let mut widths = vec![base_width; ncols];
        for (index, width) in widths.iter_mut().enumerate() {
            let extra = usable - base_width * ncols as i32;
            if (index as i32) < extra {
                *width += 1;
            }
        }
        let header_y = body_top + 1;
        fill(main_x, header_y, main_w, 1, ' ', FG, SURFACE);
        let mut x = main_x;
        for (index, column) in active_cols.iter().enumerate() {
            let width = widths[index] as usize;
            let label = format!(" {}", pad_trunc(column, width.saturating_sub(1)));
            let style = BOLD
                | if index == self.selected_col {
                    UNDERLINE
                } else {
                    0
                };
            draw(
                x,
                header_y,
                &label,
                if index == self.selected_col {
                    ACCENT
                } else {
                    MUTED
                },
                SURFACE,
                style,
            );
            x += widths[index] + gap;
        }
        let sep_y = header_y + 1;
        fill(main_x, sep_y, main_w, 1, '─', BORDER, BG);

        let data_top = sep_y + 1;
        let visible_rows = (body_top + body_h - data_top).max(1) as usize;
        self.clamp_row_scroll(visible_rows);
        for line in 0..visible_rows {
            let row_index = self.row_scroll + line;
            let Some(row) = self.active().rows.get(row_index) else {
                break;
            };
            let y = data_top + line as i32;
            let selected_row = row_index == self.selected_row && self.focus == Focus::Rows;
            let bg = if selected_row {
                SELECTION
            } else if line % 2 == 1 {
                SURFACE
            } else {
                BG
            };
            if bg != BG {
                fill(main_x, y, main_w, 1, ' ', FG, bg);
            }
            let mut x = main_x;
            for (col_index, width) in widths.iter().enumerate() {
                let text = row
                    .get(col_index)
                    .map(Value::display)
                    .unwrap_or_else(|| "NULL".into());
                let width = *width as usize;
                let label = format!(" {}", pad_trunc(&text, width.saturating_sub(1)));
                let fg = if row.get(col_index).is_some_and(Value::is_null) {
                    MUTED
                } else if selected_row && col_index == self.selected_col {
                    ACCENT
                } else {
                    FG
                };
                let width_i = width as i32;
                draw(
                    x,
                    y,
                    &label,
                    fg,
                    bg,
                    if selected_row && col_index == self.selected_col {
                        BOLD
                    } else {
                        0
                    },
                );
                x += width_i + gap;
            }
        }
        if active_rows_len == 0 {
            draw(main_x, data_top, " (no rows)", MUTED, BG, 0);
        }
        let _ = query_y;

        // Status line.
        let status_y = rows - 2;
        fill(0, status_y, cols, 1, ' ', self.status_color(), BG);
        let status = if self.status.is_empty() {
            "Press Tab to edit SQL, o to open a file".into()
        } else {
            self.status.clone()
        };
        draw(
            1,
            status_y,
            &short(&status, (cols - 2).max(1) as usize),
            if self.error { RED } else { MUTED },
            BG,
            0,
        );
        self.draw_query_bar();
    }

    fn status_color(&self) -> i32 {
        if self.error { RED } else { MUTED }
    }

    fn draw_welcome(&self) {
        let (cols, rows) = (self.cols, self.rows);
        let y = self.button_y();
        let lines = [
            ("SQLite Browser", ACCENT, BOLD),
            (
                "Browse tables and run read-only SQL in a sandboxed WebAssembly tab.",
                MUTED,
                0,
            ),
            ("", FG, 0),
            ("[ Open database ]", FG, BOLD),
            ("", FG, 0),
            (
                "o or Enter opens a .db file · Esc clears query · Ctrl+C copies a cell",
                MUTED,
                0,
            ),
        ];
        let top = (y - 3).max(4);
        for (index, (text, fg, style)) in lines.iter().enumerate() {
            let at = top + index as i32;
            if at >= rows - 3 {
                break;
            }
            let width = text.chars().count() as i32;
            let x = ((cols - width) / 2).max(0);
            if *text == "[ Open database ]" {
                fill(x - 1, at, width + 2, 1, ' ', *fg, SURFACE);
                let _ = BORDER;
            }
            if !text.is_empty() {
                draw(
                    x,
                    at,
                    text,
                    *fg,
                    if *text == "[ Open database ]" {
                        SURFACE
                    } else {
                        BG
                    },
                    *style,
                );
            }
        }
    }

    fn draw_query_bar(&self) {
        let cols = self.cols;
        let y = self.rows - 1;
        fill(0, y, cols, 1, ' ', FG, SURFACE);
        let active = self.focus == Focus::Query && self.db.is_some();
        let label = "SQL> ";
        let label_fg = if active { ACCENT } else { MUTED };
        draw(
            1,
            y,
            label,
            label_fg,
            SURFACE,
            if active { BOLD } else { 0 },
        );
        let avail = (cols - 7).max(1) as usize;
        let query_chars: Vec<char> = self.query.chars().collect();
        let cursor_chars = self.query[..self.cursor.min(self.query.len())]
            .chars()
            .count();
        let start = cursor_chars.saturating_sub(avail.saturating_sub(1));
        let shown: String = query_chars
            .iter()
            .skip(start)
            .take(avail.saturating_sub(if active { 1 } else { 0 }))
            .collect();
        if active {
            let before: String = self.query[..self.cursor.min(self.query.len())]
                .chars()
                .skip(start)
                .take(avail.saturating_sub(1))
                .collect();
            let after_start = start + before.chars().count();
            let after: String = query_chars
                .iter()
                .skip(after_start)
                .take(avail.saturating_sub(1 + before.chars().count()))
                .collect();
            draw(6, y, &before, FG, SURFACE, 0);
            let cx = 6 + before.chars().count() as i32;
            let cursor_bg = if self.cursor < self.query.len() {
                let ch = query_chars.get(after_start).copied().unwrap_or(' ');
                unsafe { set_cell(cx, y, ch as i32, BG, ACCENT) };
                after.chars().skip(1).collect::<String>()
            } else {
                unsafe { set_cell(cx, y, ' ' as i32, BG, ACCENT) };
                after
            };
            if cx + 1 < cols {
                draw(cx + 1, y, &cursor_bg, FG, SURFACE, 0);
            }
        } else if !shown.is_empty() {
            draw(6, y, &shown, MUTED, SURFACE, 0);
        } else if self.db.is_some() {
            draw(6, y, "press Tab to write a SELECT query", MUTED, SURFACE, 0);
        }
    }
}

fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    if max <= 1 {
        return "…".into();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

fn pad_trunc(text: &str, width: usize) -> String {
    let mut out: String = text.chars().take(width).collect();
    let len = out.chars().count();
    for _ in len..width {
        out.push(' ');
    }
    out
}

fn draw(x: i32, y: i32, text: &str, fg: i32, bg: i32, style: i32) {
    if text.is_empty() {
        return;
    }
    unsafe {
        if style == 0 {
            set_text(x, y, text.as_ptr(), text.len() as i32, fg, bg);
        } else {
            set_text_styled(x, y, text.as_ptr(), text.len() as i32, fg, bg, style);
        }
    }
}

fn fill(x: i32, y: i32, width: i32, height: i32, ch: char, fg: i32, bg: i32) {
    if width <= 0 || height <= 0 {
        return;
    }
    let line: String = std::iter::repeat_n(ch, width as usize).collect();
    for row in y..y + height {
        draw(x, row, &line, fg, bg, 0);
    }
}

fn rule(y: i32, cols: i32) {
    fill(0, y, cols, 1, '─', BORDER, BG);
}

/// Entry point called by Blitz when the plugin tab opens.
#[unsafe(no_mangle)]
pub extern "C" fn blitz_init(cols: i32, rows: i32, _seed: i64) {
    let s = state();
    s.cols = cols;
    s.rows = rows;
    if let Some(bytes) = storage_read_all("last.db") {
        let name = storage_read_all("last.name")
            .and_then(|raw| String::from_utf8(raw).ok())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "last.db".into());
        let _ = open_database(name, bytes, false);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn blitz_resize(cols: i32, rows: i32) {
    let s = state();
    s.cols = cols;
    s.rows = rows;
    s.draw();
}

#[unsafe(no_mangle)]
pub extern "C" fn blitz_key(code: i32) {
    state().key(code);
}

/// # Safety
/// `ptr` must be valid for `len` bytes of guest linear memory when `len > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blitz_text(ptr: *const u8, len: i32) {
    if len <= 0 {
        return;
    }
    let bytes = unsafe { slice::from_raw_parts(ptr, len as usize) };
    if let Ok(text) = std::str::from_utf8(bytes) {
        state().text(text);
    }
}

/// # Safety
/// `ptr` must be valid for `len` bytes of guest linear memory when `len > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blitz_paste(ptr: *const u8, len: i32) {
    if len <= 0 {
        return;
    }
    let bytes = unsafe { slice::from_raw_parts(ptr, len as usize) };
    if let Ok(text) = std::str::from_utf8(bytes) {
        state().paste(text);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn blitz_mouse(kind: i32, x: i32, y: i32, button: i32) {
    state().mouse(kind, x, y, button);
}

/// # Safety
/// `name_ptr` and `data_ptr` must be valid for `name_len` and `data_len` bytes respectively.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blitz_file_open(
    name_ptr: *const u8,
    name_len: i32,
    data_ptr: *const u8,
    data_len: i32,
) {
    let name = if name_len > 0 {
        let bytes = unsafe { slice::from_raw_parts(name_ptr, name_len as usize) };
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        "database".into()
    };
    if data_len <= 0 || data_len as usize > MAX_DB_BYTES {
        let s = state();
        s.error = true;
        s.status = format!("Could not open {name}: file is empty or larger than 8 MiB");
        return;
    }
    let len = data_len as usize;
    let mut bytes = Vec::with_capacity(len);
    // SAFETY: `data_ptr` is valid for `len` bytes and does not overlap the newly allocated `Vec`.
    unsafe {
        core::ptr::copy_nonoverlapping(data_ptr, bytes.as_mut_ptr(), len);
        bytes.set_len(len);
    }
    open_database(name, bytes, true);
}

#[unsafe(no_mangle)]
pub extern "C" fn blitz_render() {
    state().draw();
}
