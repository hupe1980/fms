//! Generate a disposable issuer and two independently held development identities: the
//! Control Measures controller and MSB, or the IEC 104 master and station (IEC 62351-3).
use super::Result;
use rcgen::{BasicConstraints, Certificate, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use std::{fs, io::Write, path::Path};
use time::{Duration, OffsetDateTime};

fn private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

fn write_new(path: &Path, pem: &str) -> std::io::Result<()> {
    let mut options = fs::File::options();
    options.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(pem.as_bytes())
}

fn leaf(name: &str, issuer: &Issuer<'_, KeyPair>, now: OffsetDateTime) -> Result<(Certificate, KeyPair)> {
    let mut params = CertificateParams::new(vec![format!("{name}.localhost")])?;
    params.distinguished_name.push(DnType::CommonName, name);
    params.not_before = now - Duration::minutes(1);
    params.not_after = now + Duration::days(1);
    params.use_authority_key_identifier_extension = true;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth, ExtendedKeyUsagePurpose::ClientAuth];
    let key = KeyPair::generate()?;
    Ok((params.signed_by(&key, issuer)?, key))
}

pub(crate) fn generate(out: &Path) -> Result<()> {
    issue(out, ["controller", "msb"])
}

/// Two leaves under one fresh issuer, each directory with its key, certificate, peer and issuer.
pub(crate) fn issue(out: &Path, roles: [&str; 2]) -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let mut params = CertificateParams::new(Vec::new())?;
    params.distinguished_name.push(DnType::CommonName, "FMS development issuer");
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    params.not_before = now - Duration::minutes(1);
    params.not_after = now + Duration::days(1);
    let signing_key = KeyPair::generate()?;
    let ca = params.self_signed(&signing_key)?;
    let issuer = Issuer::new(params, signing_key);
    let [first, second] = roles;
    let a = leaf(first, &issuer, now)?;
    let b = leaf(second, &issuer, now)?;
    private_dir(out).map_err(|err| format!("cannot create new identity directory: {err}"))?;
    for (name, (cert, key), peer) in [(first, &a, &b.0), (second, &b, &a.0)] {
        let dir = out.join(name);
        private_dir(&dir)?;
        write_new(&dir.join("key.pem"), &key.serialize_pem())?;
        write_new(&dir.join("cert.pem"), &cert.pem())?;
        write_new(&dir.join("peer.pem"), &peer.pem())?;
        write_new(&dir.join("ca.pem"), &ca.pem())?;
    }
    println!("Created 24-hour development identities in {} and {}", out.join(first).display(), out.join(second).display());
    Ok(())
}
