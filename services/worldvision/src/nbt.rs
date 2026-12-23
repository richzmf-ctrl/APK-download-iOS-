//! Minimal, bounds-checked NBT reader (Java Edition, big-endian).
use anyhow::{bail, Result};
use std::collections::HashMap;
use std::io::Read;

#[derive(Clone, Debug, PartialEq)]
pub enum Nbt {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Bytes(Vec<u8>),
    Str(String),
    List(Vec<Nbt>),
    Compound(HashMap<String, Nbt>),
    Ints(Vec<i32>),
    Longs(Vec<i64>),
}

struct Rd<'a>(&'a [u8]);

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.0.len() {
            bail!("truncated NBT");
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn arr<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().unwrap())
    }
    fn len(&mut self) -> Result<usize> {
        let n = i32::from_be_bytes(self.arr()?);
        Ok(n.max(0) as usize)
    }
    fn string(&mut self) -> Result<String> {
        let n = u16::from_be_bytes(self.arr()?) as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn value(&mut self, tag: u8, depth: u32) -> Result<Nbt> {
        if depth > 512 {
            bail!("NBT nested too deeply");
        }
        Ok(match tag {
            1 => Nbt::Byte(self.arr::<1>()?[0] as i8),
            2 => Nbt::Short(i16::from_be_bytes(self.arr()?)),
            3 => Nbt::Int(i32::from_be_bytes(self.arr()?)),
            4 => Nbt::Long(i64::from_be_bytes(self.arr()?)),
            5 => Nbt::Float(f32::from_be_bytes(self.arr()?)),
            6 => Nbt::Double(f64::from_be_bytes(self.arr()?)),
            7 => {
                let n = self.len()?;
                Nbt::Bytes(self.take(n)?.to_vec())
            }
            8 => Nbt::Str(self.string()?),
            9 => {
                let t = self.arr::<1>()?[0];
                let n = self.len()?;
                if t == 0 {
                    return Ok(Nbt::List(vec![]));
                }
                let mut v = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    v.push(self.value(t, depth + 1)?);
                }
                Nbt::List(v)
            }
            10 => {
                let mut m = HashMap::new();
                loop {
                    let t = self.arr::<1>()?[0];
                    if t == 0 {
                        break;
                    }
                    let k = self.string()?;
                    m.insert(k, self.value(t, depth + 1)?);
                }
                Nbt::Compound(m)
            }
            11 => {
                let n = self.len()?;
                Nbt::Ints(self.take(n.saturating_mul(4))?.chunks_exact(4).map(|c| i32::from_be_bytes(c.try_into().unwrap())).collect())
            }
            12 => {
                let n = self.len()?;
                Nbt::Longs(self.take(n.saturating_mul(8))?.chunks_exact(8).map(|c| i64::from_be_bytes(c.try_into().unwrap())).collect())
            }
            t => bail!("unknown NBT tag {t}"),
        })
    }
}

pub fn parse(data: &[u8]) -> Result<Nbt> {
    let mut r = Rd(data);
    let t = r.arr::<1>()?[0];
    if t != 10 {
        bail!("not an NBT file");
    }
    r.string()?;
    r.value(10, 0)
}

/// Read a .dat file, compressed or not.
pub fn read_file(path: &std::path::Path) -> Result<Nbt> {
    const MAX: u64 = 256 << 20;
    let raw = std::fs::read(path)?;
    if raw.starts_with(&[0x1f, 0x8b]) {
        let mut out = vec![];
        flate2::read::GzDecoder::new(&raw[..]).take(MAX).read_to_end(&mut out)?;
        parse(&out)
    } else {
        parse(&raw)
    }
}

impl Nbt {
    pub fn get(&self, k: &str) -> Option<&Nbt> {
        match self {
            Nbt::Compound(m) => m.get(k),
            _ => None,
        }
    }
    /// Follow a dotted path of compound keys.
    pub fn path(&self, p: &str) -> Option<&Nbt> {
        p.split('.').try_fold(self, |n, k| n.get(k))
    }
    pub fn i64(&self) -> Option<i64> {
        Some(match self {
            Nbt::Byte(v) => *v as i64,
            Nbt::Short(v) => *v as i64,
            Nbt::Int(v) => *v as i64,
            Nbt::Long(v) => *v,
            _ => return None,
        })
    }
    pub fn f64(&self) -> Option<f64> {
        match self {
            Nbt::Float(v) => Some(*v as f64),
            Nbt::Double(v) => Some(*v),
            _ => self.i64().map(|v| v as f64),
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Nbt::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn list(&self) -> &[Nbt] {
        match self {
            Nbt::List(l) => l,
            _ => &[],
        }
    }
    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Nbt::Bytes(b) => Some(b),
            _ => None,
        }
    }
    pub fn longs(&self) -> Option<&[i64]> {
        match self {
            Nbt::Longs(b) => Some(b),
            _ => None,
        }
    }
    /// JSON view for the file inspector. Long arrays are abbreviated.
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::{json, Value};
        match self {
            Nbt::Byte(v) => json!(v),
            Nbt::Short(v) => json!(v),
            Nbt::Int(v) => json!(v),
            // Longs exceed the exact range of JSON numbers in many clients.
            Nbt::Long(v) => json!(v.to_string()),
            Nbt::Float(v) => json!(v),
            Nbt::Double(v) => json!(v),
            Nbt::Str(s) => json!(s),
            Nbt::Bytes(b) if b.len() > 64 => json!(format!("<{} bytes>", b.len())),
            Nbt::Bytes(b) => json!(b),
            Nbt::Ints(b) if b.len() > 64 => json!(format!("<{} ints>", b.len())),
            Nbt::Ints(b) => json!(b),
            Nbt::Longs(b) => json!(format!("<{} longs>", b.len())),
            Nbt::List(l) => Value::Array(l.iter().map(|v| v.to_json()).collect()),
            Nbt::Compound(m) => {
                let mut k: Vec<_> = m.iter().collect();
                k.sort_by(|a, b| a.0.cmp(b.0));
                Value::Object(k.into_iter().map(|(k, v)| (k.clone(), v.to_json())).collect())
            }
        }
    }
}

/// Writer used by tests to build genuine Anvil fixtures.
pub mod write {
    use super::Nbt;
    fn s(o: &mut Vec<u8>, v: &str) {
        o.extend((v.len() as u16).to_be_bytes());
        o.extend(v.as_bytes());
    }
    fn tag(v: &Nbt) -> u8 {
        match v {
            Nbt::Byte(_) => 1,
            Nbt::Short(_) => 2,
            Nbt::Int(_) => 3,
            Nbt::Long(_) => 4,
            Nbt::Float(_) => 5,
            Nbt::Double(_) => 6,
            Nbt::Bytes(_) => 7,
            Nbt::Str(_) => 8,
            Nbt::List(_) => 9,
            Nbt::Compound(_) => 10,
            Nbt::Ints(_) => 11,
            Nbt::Longs(_) => 12,
        }
    }
    fn val(o: &mut Vec<u8>, v: &Nbt) {
        match v {
            Nbt::Byte(v) => o.push(*v as u8),
            Nbt::Short(v) => o.extend(v.to_be_bytes()),
            Nbt::Int(v) => o.extend(v.to_be_bytes()),
            Nbt::Long(v) => o.extend(v.to_be_bytes()),
            Nbt::Float(v) => o.extend(v.to_be_bytes()),
            Nbt::Double(v) => o.extend(v.to_be_bytes()),
            Nbt::Bytes(b) => {
                o.extend((b.len() as i32).to_be_bytes());
                o.extend(b);
            }
            Nbt::Str(v) => s(o, v),
            Nbt::List(l) => {
                o.push(l.first().map_or(0, tag));
                o.extend((l.len() as i32).to_be_bytes());
                l.iter().for_each(|v| val(o, v));
            }
            Nbt::Compound(m) => {
                for (k, v) in m {
                    o.push(tag(v));
                    s(o, k);
                    val(o, v);
                }
                o.push(0);
            }
            Nbt::Ints(b) => {
                o.extend((b.len() as i32).to_be_bytes());
                b.iter().for_each(|v| o.extend(v.to_be_bytes()));
            }
            Nbt::Longs(b) => {
                o.extend((b.len() as i32).to_be_bytes());
                b.iter().for_each(|v| o.extend(v.to_be_bytes()));
            }
        }
    }
    pub fn to_bytes(v: &Nbt) -> Vec<u8> {
        let mut o = vec![10, 0, 0];
        val(&mut o, v);
        o
    }
}
