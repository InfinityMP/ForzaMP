//! A bounded, read-only reader of the game database `gamedbRC.slt` (a plain SQLite 3 file):
//! `sqlite_master`, rowid tables walked in rowid order, records with overflow pages, and the
//! values Python's `sqlite3` returns (an integer stored in a REAL-affinity column comes back as
//! a float; an `INTEGER PRIMARY KEY` column is the rowid). No index, no WAL, no WITHOUT ROWID
//! table: what the extractors read needs none of them.

/// The largest database read.
pub const MAX_FILE: usize = 64 << 20;
/// The deepest b-tree walked.
pub const MAX_DEPTH: usize = 32;
/// The most columns a table may declare (SQLite's own default limit).
pub const MAX_COLUMNS: usize = 2000;

/// A value as Python's `sqlite3` returns it.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    /// NULL.
    Null,
    /// INTEGER.
    Int(i64),
    /// REAL.
    Real(f64),
    /// TEXT (UTF-8).
    Text(String),
    /// BLOB.
    Blob(Vec<u8>),
}

impl Val {
    /// SQLite's ordering (NULL < numbers < text < blob; BINARY collation).
    pub fn cmp_sql(&self, other: &Val) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        fn class(v: &Val) -> u8 {
            match v {
                Val::Null => 0,
                Val::Int(_) | Val::Real(_) => 1,
                Val::Text(_) => 2,
                Val::Blob(_) => 3,
            }
        }
        match (self, other) {
            (Val::Int(a), Val::Int(b)) => a.cmp(b),
            (Val::Int(_) | Val::Real(_), Val::Int(_) | Val::Real(_)) => {
                let (a, b) = (self.num().unwrap_or(0.0), other.num().unwrap_or(0.0));
                a.partial_cmp(&b).unwrap_or(Ordering::Equal)
            }
            (Val::Text(a), Val::Text(b)) => a.as_bytes().cmp(b.as_bytes()),
            (Val::Blob(a), Val::Blob(b)) => a.cmp(b),
            _ => class(self).cmp(&class(other)),
        }
    }

    /// The number, if any.
    pub fn num(&self) -> Option<f64> {
        match self {
            Val::Int(i) => Some(*i as f64),
            Val::Real(f) => Some(*f),
            _ => None,
        }
    }

    /// Python truthiness of the value.
    pub fn truthy(&self) -> bool {
        match self {
            Val::Null => false,
            Val::Int(i) => *i != 0,
            Val::Real(f) => *f != 0.0,
            Val::Text(s) => !s.is_empty(),
            Val::Blob(b) => !b.is_empty(),
        }
    }
}

/// An open database.
pub struct Db<'a> {
    b: &'a [u8],
    page_size: usize,
    usable: usize,
    pages: usize,
    tables: Vec<TableDef>,
}

/// A table of `sqlite_master`.
#[derive(Clone, Debug)]
pub struct TableDef {
    /// Its name.
    pub name: String,
    root: u32,
    columns: Vec<Column>,
}

#[derive(Clone, Debug)]
struct Column {
    name: String,
    real: bool,
    rowid: bool,
    integer: bool,
    default: bool,
}

/// The callback of a table walk: (rowid, record).
type RowFn<'f> = dyn FnMut(i64, &[Val]) -> Result<(), String> + 'f;

/// A row: the table's columns in declaration order.
pub type Row = Vec<Val>;

impl<'a> Db<'a> {
    /// Opens the database bytes; `Err` says why they are not readable.
    pub fn open(b: &'a [u8]) -> Result<Db<'a>, String> {
        if b.len() > MAX_FILE {
            return Err(format!("is larger than {MAX_FILE} bytes"));
        }
        if b.len() < 100 || &b[..16] != b"SQLite format 3\0" {
            return Err("is not an SQLite 3 database".into());
        }
        let raw = usize::from(u16::from_be_bytes([b[16], b[17]]));
        let page_size = if raw == 1 { 65536 } else { raw };
        if page_size < 512 || !page_size.is_power_of_two() {
            return Err(format!("has a bad page size {raw}"));
        }
        if b[18] == 2 || b[19] == 2 {
            return Err("is in WAL mode".into());
        }
        let usable = page_size - usize::from(b[20]);
        if usable < 480 {
            return Err("has too many reserved bytes".into());
        }
        let enc = u32::from_be_bytes([b[56], b[57], b[58], b[59]]);
        if enc != 1 && enc != 0 {
            return Err("is not UTF-8".into());
        }
        let pages = b.len() / page_size;
        let mut db = Db {
            b,
            page_size,
            usable,
            pages,
            tables: Vec::new(),
        };
        let mut tables = Vec::new();
        db.walk(1, &mut |_rowid, rec: &[Val]| {
            if let [Val::Text(kind), Val::Text(name), _, root, sql, ..] = rec
                && kind == "table"
            {
                let root = match root {
                    Val::Int(r) if *r > 0 => *r as u32,
                    _ => return Err(format!("table {name} has no root page")),
                };
                let Val::Text(sql) = sql else {
                    return Err(format!("table {name} has no SQL"));
                };
                tables.push((name.clone(), root, sql.clone()));
            }
            Ok(())
        })?;
        for (name, root, sql) in tables {
            // Only the tables the extractors read must parse.
            let columns = parse_columns(&sql).unwrap_or_default();
            db.tables.push(TableDef {
                name,
                root,
                columns,
            });
        }
        Ok(db)
    }

    /// The table `name` (ASCII case-insensitive, as SQLite resolves it).
    pub fn table(&self, name: &str) -> Result<&TableDef, String> {
        let t = self
            .tables
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("has no table {name}"))?;
        if t.columns.is_empty() {
            return Err(format!(
                "table {name}: its CREATE TABLE is not one this reader supports"
            ));
        }
        Ok(t)
    }

    /// Every row of `table` in rowid order, with only `columns` (by name, case-insensitive).
    pub fn select(&self, table: &str, columns: &[&str]) -> Result<Vec<Row>, String> {
        let t = self.table(table)?;
        let mut at = Vec::with_capacity(columns.len());
        for c in columns {
            let i = t
                .columns
                .iter()
                .position(|col| col.name.eq_ignore_ascii_case(c))
                .ok_or_else(|| format!("table {table} has no column {c}"))?;
            at.push(i);
        }
        let mut rows = Vec::new();
        self.walk(t.root, &mut |rowid, rec| {
            let mut row = Vec::with_capacity(at.len());
            for &i in &at {
                let col = &t.columns[i];
                let v = if col.rowid {
                    Val::Int(rowid)
                } else {
                    match rec.get(i) {
                        Some(v) => v.clone(),
                        None if col.default => {
                            return Err(format!(
                                "table {table}: a row lacks column {} (it has a DEFAULT)",
                                col.name
                            ));
                        }
                        None => Val::Null,
                    }
                };
                row.push(match v {
                    Val::Int(i) if col.real => Val::Real(i as f64),
                    v => v,
                });
            }
            rows.push(row);
            Ok(())
        })?;
        Ok(rows)
    }

    fn page(&self, n: u32) -> Result<&'a [u8], String> {
        let n = n as usize;
        if n == 0 || n > self.pages {
            return Err(format!("names page {n}, beyond the file"));
        }
        Ok(&self.b[(n - 1) * self.page_size..n * self.page_size])
    }

    /// Calls `each(rowid, record)` for every cell of the table b-tree at `root`, in order.
    fn walk(&self, root: u32, each: &mut RowFn<'_>) -> Result<(), String> {
        let mut seen = vec![false; self.pages + 1];
        self.walk_page(root, 0, &mut seen, each)
    }

    fn walk_page(
        &self,
        n: u32,
        depth: usize,
        seen: &mut [bool],
        each: &mut RowFn<'_>,
    ) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("has a b-tree deeper than the reader's bound".into());
        }
        let page = self.page(n)?;
        if std::mem::replace(&mut seen[n as usize], true) {
            return Err(format!("page {n} is reached twice"));
        }
        let h = if n == 1 { 100 } else { 0 };
        let kind = page[h];
        let cells = usize::from(u16::from_be_bytes([page[h + 3], page[h + 4]]));
        let header = if kind == 0x05 { 12 } else { 8 };
        let ptrs = h + header;
        if ptrs + 2 * cells > self.usable {
            return Err(format!("page {n} has more cells than fit"));
        }
        let cell_at = |i: usize| -> Result<usize, String> {
            let p = usize::from(u16::from_be_bytes([
                page[ptrs + 2 * i],
                page[ptrs + 2 * i + 1],
            ]));
            if p < ptrs + 2 * cells || p >= self.usable {
                return Err(format!("page {n} has a cell outside it"));
            }
            Ok(p)
        };
        match kind {
            0x05 => {
                for i in 0..cells {
                    let p = cell_at(i)?;
                    if p + 4 > self.usable {
                        return Err(format!("page {n} has a short cell"));
                    }
                    let child =
                        u32::from_be_bytes([page[p], page[p + 1], page[p + 2], page[p + 3]]);
                    self.walk_page(child, depth + 1, seen, each)?;
                }
                let right =
                    u32::from_be_bytes([page[h + 8], page[h + 9], page[h + 10], page[h + 11]]);
                self.walk_page(right, depth + 1, seen, each)
            }
            0x0D => {
                for i in 0..cells {
                    let p = cell_at(i)?;
                    let (len, a) = varint(&page[..self.usable], p).ok_or("a bad cell")?;
                    let (rowid, c) = varint(&page[..self.usable], p + a).ok_or("a bad cell")?;
                    let payload = self.payload(page, p + a + c, len as usize, n)?;
                    let rec = record(&payload).map_err(|e| format!("page {n}: {e}"))?;
                    each(rowid as i64, &rec)?;
                }
                Ok(())
            }
            other => Err(format!(
                "page {n} is not a table b-tree page (type {other:#x})"
            )),
        }
    }

    fn payload(&self, page: &[u8], at: usize, len: usize, n: u32) -> Result<Vec<u8>, String> {
        if len > MAX_FILE {
            return Err(format!("page {n} has a payload larger than the file"));
        }
        let u = self.usable;
        let x = u - 35;
        let local = if len <= x {
            len
        } else {
            let m = ((u - 12) * 32 / 255) - 23;
            let k = m + (len - m) % (u - 4);
            if k <= x { k } else { m }
        };
        let end = at + local;
        if end > u || (local < len && end + 4 > u) {
            return Err(format!("page {n} has a cell past its end"));
        }
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(&page[at..end]);
        if local < len {
            let mut next =
                u32::from_be_bytes([page[end], page[end + 1], page[end + 2], page[end + 3]]);
            let mut hops = 0usize;
            while out.len() < len {
                hops += 1;
                if next == 0 || hops > self.pages {
                    return Err(format!("page {n} has a broken overflow chain"));
                }
                let o = self.page(next)?;
                next = u32::from_be_bytes([o[0], o[1], o[2], o[3]]);
                let take = (len - out.len()).min(u - 4);
                out.extend_from_slice(&o[4..4 + take]);
            }
        }
        Ok(out)
    }
}

/// An SQLite varint at `at`: (value, length).
pub fn varint(b: &[u8], at: usize) -> Option<(u64, usize)> {
    let mut v: u64 = 0;
    for i in 0..9 {
        let c = *b.get(at + i)?;
        if i == 8 {
            return Some(((v << 8) | u64::from(c), 9));
        }
        v = (v << 7) | u64::from(c & 0x7F);
        if c & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

fn record(p: &[u8]) -> Result<Vec<Val>, String> {
    let (hlen, mut at) = varint(p, 0).ok_or("a bad record header")?;
    let hlen = hlen as usize;
    if hlen > p.len() || hlen < at {
        return Err("a bad record header".into());
    }
    let mut body = hlen;
    let mut out = Vec::new();
    while at < hlen {
        if out.len() >= MAX_COLUMNS {
            return Err("a record with too many columns".into());
        }
        let (t, n) = varint(&p[..hlen], at).ok_or("a bad record header")?;
        at += n;
        let size = match t {
            0 | 8 | 9 => 0,
            1..=4 => t as usize,
            5 => 6,
            6 | 7 => 8,
            10 | 11 => return Err("a reserved serial type".into()),
            t => ((t - 12) / 2) as usize,
        };
        let v = p
            .get(body..body + size)
            .ok_or("a record shorter than its header")?;
        body += size;
        out.push(match t {
            0 => Val::Null,
            8 => Val::Int(0),
            9 => Val::Int(1),
            1..=6 => {
                let mut x: i64 = if v[0] & 0x80 != 0 { -1 } else { 0 };
                for &byte in v {
                    x = (x << 8) | i64::from(byte);
                }
                Val::Int(x)
            }
            7 => Val::Real(f64::from_be_bytes(v.try_into().map_err(|_| "a bad REAL")?)),
            t if t % 2 == 0 => Val::Blob(v.to_vec()),
            _ => Val::Text(
                String::from_utf8(v.to_vec()).map_err(|_| "a TEXT value that is not UTF-8")?,
            ),
        });
    }
    Ok(out)
}

/// The columns of a `CREATE TABLE` statement.
fn parse_columns(sql: &str) -> Result<Vec<Column>, String> {
    let open = sql.find('(').ok_or("no column list")?;
    let close = sql.rfind(')').ok_or("no column list")?;
    if close <= open {
        return Err("no column list".into());
    }
    let tail = sql[close + 1..].to_ascii_uppercase();
    if tail.contains("WITHOUT") {
        return Err("a WITHOUT ROWID table".into());
    }
    let mut defs = Vec::new();
    let (mut depth, mut start, mut quote) = (0i32, open + 1, None::<char>);
    for (i, c) in sql[..close].char_indices().skip_while(|(i, _)| *i <= open) {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '[') => quote = Some(']'),
            (None, '"' | '`' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, ',') if depth == 0 => {
                defs.push(&sql[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    defs.push(&sql[start..close]);
    let mut cols: Vec<Column> = Vec::new();
    let mut table_pk: Option<String> = None;
    for def in defs {
        let tokens = tokenize(def);
        let Some(first) = tokens.first() else {
            continue;
        };
        let upper = first.1.to_ascii_uppercase();
        if !first.0
            && matches!(
                upper.as_str(),
                "CONSTRAINT" | "PRIMARY" | "UNIQUE" | "CHECK" | "FOREIGN"
            )
        {
            if upper == "PRIMARY" {
                // PRIMARY KEY (<one column>)
                let names: Vec<&(bool, String)> = tokens
                    .iter()
                    .skip(2)
                    .filter(|t| t.1 != "(" && t.1 != ")")
                    .collect();
                if names.len() == 1 {
                    table_pk = Some(names[0].1.clone());
                }
            }
            continue;
        }
        let mut ty = Vec::new();
        let mut rest = tokens[1..].iter();
        let mut constraints = Vec::new();
        for t in rest.by_ref() {
            let u = t.1.to_ascii_uppercase();
            if !t.0
                && matches!(
                    u.as_str(),
                    "CONSTRAINT"
                        | "PRIMARY"
                        | "NOT"
                        | "NULL"
                        | "UNIQUE"
                        | "CHECK"
                        | "DEFAULT"
                        | "COLLATE"
                        | "REFERENCES"
                        | "GENERATED"
                        | "AS"
                )
            {
                constraints.push(u);
                break;
            }
            ty.push(u);
        }
        constraints.extend(rest.map(|t| t.1.to_ascii_uppercase()));
        let ty = ty.join(" ");
        let pk = constraints
            .windows(2)
            .any(|w| w[0] == "PRIMARY" && w[1] == "KEY")
            && !constraints.iter().any(|c| c == "DESC");
        cols.push(Column {
            name: first.1.clone(),
            real: affinity_real(&ty),
            rowid: pk && ty == "INTEGER",
            integer: ty == "INTEGER",
            default: constraints.iter().any(|c| c == "DEFAULT"),
        });
        if cols.len() > MAX_COLUMNS {
            return Err("too many columns".into());
        }
    }
    if let Some(pk) = table_pk
        && let Some(c) = cols.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&pk))
    {
        c.rowid = c.integer;
    }
    if cols.is_empty() {
        return Err("no columns".into());
    }
    Ok(cols)
}

/// SQLite's affinity rule: REAL when the type has no INT, CHAR, CLOB, TEXT or BLOB and has
/// REAL, FLOA or DOUB.
fn affinity_real(ty: &str) -> bool {
    if ty.contains("INT") || ty.contains("CHAR") || ty.contains("CLOB") || ty.contains("TEXT") {
        return false;
    }
    if ty.contains("BLOB") || ty.is_empty() {
        return false;
    }
    ty.contains("REAL") || ty.contains("FLOA") || ty.contains("DOUB")
}

/// (quoted, text) tokens of a column definition; parentheses are their own tokens.
fn tokenize(def: &str) -> Vec<(bool, String)> {
    let mut out = Vec::new();
    let mut chars = def.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if matches!(c, '[' | '"' | '`' | '\'') {
            chars.next();
            let end = if c == '[' { ']' } else { c };
            let mut s = String::new();
            while let Some(d) = chars.next() {
                if d == end {
                    if end != ']' && chars.peek() == Some(&end) {
                        chars.next();
                        s.push(end);
                        continue;
                    }
                    break;
                }
                s.push(d);
            }
            // A quoted string literal is a value, not a name, but both only matter as tokens.
            out.push((c != '\'', s));
        } else if matches!(c, '(' | ')' | ',') {
            chars.next();
            out.push((false, c.to_string()));
        } else {
            let mut s = String::new();
            while let Some(&d) = chars.peek() {
                if d.is_whitespace() || matches!(d, '(' | ')' | ',' | '[' | '"' | '`' | '\'') {
                    break;
                }
                s.push(d);
                chars.next();
            }
            out.push((false, s));
        }
    }
    out
}
