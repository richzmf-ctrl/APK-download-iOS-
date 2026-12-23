//! SQLite persistence. Tokens and pairing codes are stored only as SHA-256 hashes.
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Mutex;
use zmf_protocol::Role;
use zmf_security::sha256_hex;

pub struct Db(Mutex<Connection>);

#[derive(Clone, Debug)]
pub struct Principal {
    pub id: String,
    pub name: String,
    pub role: Role,
}

/// Sessions expire after this long without use.
const SESSION_SECS: i64 = 90 * 86400;

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
fn role_str(r: Role) -> String {
    json!(r).as_str().unwrap().into()
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let c = Connection::open(path)?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
             CREATE TABLE IF NOT EXISTS docs(kind TEXT, id TEXT, json TEXT NOT NULL, PRIMARY KEY(kind,id));
             CREATE TABLE IF NOT EXISTS tokens(id TEXT PRIMARY KEY, name TEXT, role TEXT, hash TEXT UNIQUE, created INT, last_seen INT, expires INT);
             CREATE TABLE IF NOT EXISTS pairing(hash TEXT PRIMARY KEY, role TEXT, expires INT);
             CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT, time INT, kind TEXT, server TEXT, title TEXT, body TEXT);
             CREATE TABLE IF NOT EXISTS audit(seq INTEGER PRIMARY KEY AUTOINCREMENT, time INT, actor TEXT, role TEXT, action TEXT, status INT, detail TEXT);
             CREATE TABLE IF NOT EXISTS sessions(server TEXT, name TEXT, uuid TEXT, joined INT, left_at INT);
             CREATE INDEX IF NOT EXISTS sessions_i ON sessions(server, name);
             CREATE TABLE IF NOT EXISTS applications(id TEXT PRIMARY KEY, server TEXT, created INT, status TEXT, json TEXT);",
        )?;
        Ok(Self(Mutex::new(c)))
    }
    fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Documents
    pub fn put<T: Serialize>(&self, kind: &str, id: &str, v: &T) -> Result<()> {
        self.c().execute("INSERT INTO docs VALUES(?1,?2,?3) ON CONFLICT(kind,id) DO UPDATE SET json=?3", params![kind, id, serde_json::to_string(v)?])?;
        Ok(())
    }
    pub fn get<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Option<T> {
        let s: Option<String> = self.c().query_row("SELECT json FROM docs WHERE kind=?1 AND id=?2", params![kind, id], |r| r.get(0)).optional().ok()?;
        serde_json::from_str(&s?).ok()
    }
    pub fn all<T: DeserializeOwned>(&self, kind: &str) -> Vec<T> {
        let c = self.c();
        let Ok(mut q) = c.prepare("SELECT json FROM docs WHERE kind=?1") else { return vec![] };
        let rows = q.query_map([kind], |r| r.get::<_, String>(0));
        rows.into_iter().flatten().flatten().filter_map(|s| serde_json::from_str(&s).ok()).collect()
    }
    pub fn del(&self, kind: &str, id: &str) -> Result<()> {
        self.c().execute("DELETE FROM docs WHERE kind=?1 AND id=?2", params![kind, id])?;
        Ok(())
    }

    // Pairing and sessions
    pub fn new_pairing(&self, role: Role, ttl_secs: i64) -> Result<String> {
        let code = zmf_security::new_pairing_code();
        let c = self.c();
        c.execute("DELETE FROM pairing WHERE expires<?1", [now()])?;
        c.execute("INSERT INTO pairing VALUES(?1,?2,?3)", params![sha256_hex(code.as_bytes()), role_str(role), now() + ttl_secs])?;
        Ok(code)
    }
    /// Consume a one-time code. The delete makes reuse impossible even for concurrent requests.
    pub fn redeem(&self, code: &str, device: &str) -> Result<Option<(String, Principal)>> {
        let h = sha256_hex(zmf_security::normalize_code(code).as_bytes());
        let role: Option<String> = self.c().query_row("DELETE FROM pairing WHERE hash=?1 AND expires>=?2 RETURNING role", params![h, now()], |r| r.get(0)).optional()?;
        let Some(role) = role.and_then(|r| r.parse::<Role>().ok()) else { return Ok(None) };
        let token = zmf_security::new_token();
        let p = Principal { id: uuid::Uuid::new_v4().to_string(), name: device.chars().filter(|c| !c.is_control()).take(60).collect(), role };
        self.c().execute("INSERT INTO tokens VALUES(?1,?2,?3,?4,?5,?5,?6)", params![p.id, p.name, role_str(role), sha256_hex(token.as_bytes()), now(), now() + SESSION_SECS])?;
        Ok(Some((token, p)))
    }
    pub fn auth(&self, token: &str) -> Option<Principal> {
        let c = self.c();
        let h = sha256_hex(token.as_bytes());
        let (id, name, role, seen): (String, String, String, i64) =
            c.query_row("SELECT id,name,role,last_seen FROM tokens WHERE hash=?1 AND expires>?2", params![h, now()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional().ok()??;
        if now() - seen > 60 {
            c.execute("UPDATE tokens SET last_seen=?1, expires=?2 WHERE id=?3", params![now(), now() + SESSION_SECS, id]).ok();
        }
        Some(Principal { id, name, role: role.parse().ok()? })
    }
    pub fn devices(&self) -> Result<Vec<Value>> {
        let c = self.c();
        let mut q = c.prepare("SELECT id,name,role,created,last_seen,expires FROM tokens ORDER BY created")?;
        let r = q.query_map([], |r| Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "role": r.get::<_, String>(2)?, "created": r.get::<_, i64>(3)?, "last_seen": r.get::<_, i64>(4)?, "expires": r.get::<_, i64>(5)?})))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }
    pub fn revoke(&self, id: &str) -> Result<bool> {
        Ok(self.c().execute("DELETE FROM tokens WHERE id=?1", [id])? > 0)
    }

    // Events and audit
    pub fn event(&self, kind: &str, server: Option<&str>, title: &str, body: &str) -> Result<Value> {
        let c = self.c();
        let t = now();
        c.execute("INSERT INTO events(time,kind,server,title,body) VALUES(?1,?2,?3,?4,?5)", params![t, kind, server, title, body])?;
        let seq = c.last_insert_rowid();
        if seq % 200 == 0 {
            c.execute("DELETE FROM events WHERE seq<?1", [seq - 5000])?;
        }
        Ok(json!({"seq": seq, "time": t, "kind": kind, "server_id": server, "title": title, "body": body}))
    }
    pub fn events(&self, after: i64, limit: i64) -> Result<Vec<Value>> {
        let c = self.c();
        let mut q = c.prepare("SELECT seq,time,kind,server,title,body FROM events WHERE seq>?1 ORDER BY seq DESC LIMIT ?2")?;
        let r = q.query_map([after, limit], |r| Ok(json!({"seq": r.get::<_, i64>(0)?, "time": r.get::<_, i64>(1)?, "kind": r.get::<_, String>(2)?, "server_id": r.get::<_, Option<String>>(3)?, "title": r.get::<_, String>(4)?, "body": r.get::<_, String>(5)?})))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }
    pub fn audit(&self, actor: &str, role: &str, action: &str, status: u16, detail: &str) {
        self.c().execute("INSERT INTO audit(time,actor,role,action,status,detail) VALUES(?1,?2,?3,?4,?5,?6)", params![now(), actor, role, action, status, detail]).ok();
    }
    pub fn audit_log(&self, limit: i64) -> Result<Vec<Value>> {
        let c = self.c();
        let mut q = c.prepare("SELECT seq,time,actor,role,action,status,detail FROM audit ORDER BY seq DESC LIMIT ?1")?;
        let r = q.query_map([limit], |r| Ok(json!({"seq": r.get::<_, i64>(0)?, "time": r.get::<_, i64>(1)?, "actor": r.get::<_, String>(2)?, "role": r.get::<_, String>(3)?, "action": r.get::<_, String>(4)?, "status": r.get::<_, i64>(5)?, "detail": r.get::<_, String>(6)?})))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    // Player sessions
    pub fn joined(&self, server: &str, name: &str, uuid: Option<&str>) {
        self.c().execute("INSERT INTO sessions VALUES(?1,?2,?3,?4,NULL)", params![server, name, uuid, now()]).ok();
    }
    /// Close open sessions of one player, or of everybody when the server stops.
    pub fn left(&self, server: &str, name: Option<&str>) {
        self.c().execute("UPDATE sessions SET left_at=?1 WHERE server=?2 AND left_at IS NULL AND (?3 IS NULL OR name=?3)", params![now(), server, name]).ok();
    }
    pub fn session_history(&self, server: &str, name: &str) -> Result<Vec<Value>> {
        let c = self.c();
        let mut q = c.prepare("SELECT joined,left_at FROM sessions WHERE server=?1 AND name=?2 ORDER BY joined DESC LIMIT 50")?;
        let r = q.query_map([server, name], |r| Ok(json!({"joined": r.get::<_, i64>(0)?, "left": r.get::<_, Option<i64>>(1)?})))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }
    pub fn session_totals(&self, server: &str) -> Result<Vec<(String, Option<String>, i64, i64)>> {
        let c = self.c();
        let mut q = c.prepare("SELECT name, MAX(uuid), MAX(joined), SUM(COALESCE(left_at,?2)-joined) FROM sessions WHERE server=?1 GROUP BY name")?;
        let r = q.query_map(params![server, now()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    // SMP applications
    pub fn add_application(&self, server: &str, v: &Value) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.c().execute("INSERT INTO applications VALUES(?1,?2,?3,'pending',?4)", params![id, server, now(), v.to_string()])?;
        Ok(id)
    }
    pub fn applications(&self, server: &str) -> Result<Vec<Value>> {
        let c = self.c();
        let mut q = c.prepare("SELECT id,created,status,json FROM applications WHERE server=?1 ORDER BY created DESC LIMIT 500")?;
        let r = q.query_map([server], |r| {
            let mut v: Value = serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or(json!({}));
            v["id"] = json!(r.get::<_, String>(0)?);
            v["created"] = json!(r.get::<_, i64>(1)?);
            v["status"] = json!(r.get::<_, String>(2)?);
            Ok(v)
        })?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }
    pub fn set_application(&self, server: &str, id: &str, status: &str) -> Result<bool> {
        Ok(self.c().execute("UPDATE applications SET status=?1 WHERE id=?2 AND server=?3", params![status, id, server])? > 0)
    }
    /// Remove everything that belongs to one server.
    pub fn forget_server(&self, id: &str) -> Result<()> {
        let c = self.c();
        for sql in ["DELETE FROM docs WHERE id=?1 AND kind IN ('server','content','waypoints','form','pid')", "DELETE FROM sessions WHERE server=?1", "DELETE FROM applications WHERE server=?1"] {
            c.execute(sql, [id])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pairing_is_one_time_and_revocable() {
        let t = tempfile::tempdir().unwrap();
        let db = Db::open(&t.path().join("x.db")).unwrap();
        let code = db.new_pairing(Role::Moderator, 60).unwrap();
        let (tok, p) = db.redeem(&code.to_lowercase(), "phone").unwrap().unwrap();
        assert_eq!(p.role, Role::Moderator);
        assert!(db.redeem(&code, "phone2").unwrap().is_none(), "code works once");
        assert_eq!(db.auth(&tok).unwrap().id, p.id);
        assert!(db.auth("nope").is_none());
        assert!(db.revoke(&p.id).unwrap());
        assert!(db.auth(&tok).is_none());
        let old = db.new_pairing(Role::Owner, -1).unwrap();
        assert!(db.redeem(&old, "late").unwrap().is_none(), "expired");
    }
}
