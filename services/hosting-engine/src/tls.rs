//! Self-signed certificate. Clients pin its SHA-256 fingerprint, received while pairing.
use anyhow::Result;
use std::path::Path;

/// Create the certificate on first use and return the fingerprint of its DER encoding.
pub fn ensure(dir: &Path) -> Result<String> {
    let (cert, key, fp) = (dir.join("cert.pem"), dir.join("key.pem"), dir.join("fingerprint"));
    if !(cert.exists() && key.exists() && fp.exists()) {
        let mut p = rcgen::CertificateParams::new(vec!["zmf-engine.local".to_string()])?;
        p.distinguished_name = rcgen::DistinguishedName::new();
        p.distinguished_name.push(rcgen::DnType::CommonName, "ZMF Hosting Engine");
        p.not_before = rcgen::date_time_ymd(2025, 1, 1);
        p.not_after = rcgen::date_time_ymd(2045, 1, 1);
        let k = rcgen::KeyPair::generate()?;
        let c = p.self_signed(&k)?;
        std::fs::write(&key, k.serialize_pem())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::write(&cert, c.pem())?;
        std::fs::write(&fp, zmf_security::sha256_hex(c.der()))?;
    }
    Ok(std::fs::read_to_string(fp)?.trim().to_string())
}
