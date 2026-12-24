//! Generate a disposable issuer and its independently held development identities: the
//! Control Measures controller and MSB, the IEC 104 master and station (IEC 62351-3), or the
//! three nodes of an `fmsd monitor --cluster` group.
use super::Result;
use energy_api::transport::content_security::{self as cs, ContentSigningKey};
use rcgen::{BasicConstraints, Certificate, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use std::{fs, io::Write, path::Path};
use time::{Duration, OffsetDateTime};

/// A role's TR-03116-3 content-signing key and certificate (`signing.key`, `signing.pem`).
pub(crate) struct Signer {
    key: ContentSigningKey,
    cert: String,
}

impl Signer {
    pub(crate) fn load(dir: &Path) -> Result<Self> {
        use rustls::pki_types::{CertificateDer, pem::PemObject};
        let key = cs::signing_key_from_pem(&fs::read_to_string(dir.join("signing.key"))?)?;
        let cert = CertificateDer::from_pem_file(dir.join("signing.pem")).map_err(|e| format!("signing.pem: {e}"))?;
        Ok(Self { key, cert: cs::cert_header_value(&cert) })
    }

    /// Add the content signature over `url`, exactly as sent, to a request without a body.
    pub(crate) fn sign(&self, request: reqwest::RequestBuilder, url: &str, tx: &str, created: &str) -> Result<reqwest::RequestBuilder> {
        let inputs = cs::SignedInputs { uri: url, payload: &[], creation_date_time: created, transaction_id: tx, initial_transaction_id: None };
        let (digest, signature) = cs::sign_request(&inputs, &self.key)?;
        Ok(request.header(cs::HEADER_DIGEST, digest).header(cs::HEADER_SIGNATURE, signature).header(cs::HEADER_CERT, &self.cert))
    }
}

/// A brainpoolP256r1 content-signing leaf under the issuer (TR-03109-4: key usage
/// digitalSignature, critical, no extended key usage) as PEM certificate and PKCS#8 key.
/// rcgen writes no brainpool key, so x509-cert builds this one.
fn content_signer(issuer_der: &[u8], issuer_key: &KeyPair, name: &str) -> Result<(String, String)> {
    use p256::elliptic_curve::Generate;
    use p256::pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
    use x509_cert::builder::{Builder, CertificateBuilder, profile::BuilderProfile};
    use x509_cert::der::{Decode, EncodePem};
    use x509_cert::ext::{Extension, ToExtension, pkix::KeyUsage, pkix::KeyUsages};
    use x509_cert::name::Name;
    use x509_cert::spki::{SubjectPublicKeyInfoOwned, SubjectPublicKeyInfoRef};
    struct Leaf(Name, Name);
    impl BuilderProfile for Leaf {
        fn get_issuer(&self, _: &Name) -> Name {
            self.0.clone()
        }
        fn get_subject(&self) -> Name {
            self.1.clone()
        }
        fn build_extensions(
            &self,
            _: SubjectPublicKeyInfoRef<'_>,
            _: SubjectPublicKeyInfoRef<'_>,
            tbs: &x509_cert::TbsCertificate,
        ) -> x509_cert::builder::Result<Vec<Extension>> {
            Ok(vec![KeyUsage(KeyUsages::DigitalSignature.into()).to_extension(tbs.subject(), &[])?])
        }
    }
    let issuer = x509_cert::Certificate::from_der(issuer_der)?.tbs_certificate().subject().clone();
    let key = ContentSigningKey::generate();
    let spki = SubjectPublicKeyInfoOwned::from_key(key.verifying_key())?;
    let validity = x509_cert::time::Validity::from_now(std::time::Duration::from_secs(86_400))?;
    let serial = x509_cert::serial_number::SerialNumber::from(u32::from_be_bytes(*b"sign"));
    let ca = p256::ecdsa::SigningKey::from_pkcs8_der(&issuer_key.serialize_der()).map_err(|e| format!("issuer key: {e}"))?;
    let profile = Leaf(issuer, format!("CN={name}").parse()?);
    let cert = CertificateBuilder::new(profile, serial, validity, spki)?.build::<_, p256::ecdsa::DerSignature>(&ca)?;
    Ok((cert.to_pem(LineEnding::LF)?, key.to_pkcs8_pem(LineEnding::LF)?.to_string()))
}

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
    // The IP name lets a commissioned sender reach the lab peer at https://127.0.0.1 by chain.
    let mut params = CertificateParams::new(vec![format!("{name}.localhost"), "127.0.0.1".to_owned()])?;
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
    issue(out, &["controller", "msb"])
}

/// Three nodes on loopback, each with a `cluster.json` for `fmsd monitor --cluster`.
pub(crate) fn cluster(out: &Path, first_port: u16) -> Result<()> {
    let nodes = [(1_u16, "node-1"), (2, "node-2"), (3, "node-3")];
    let address = |n: u16| first_port.checked_add(n - 1).map(|port| format!("127.0.0.1:{port}")).ok_or("first port too high");
    let members = nodes.iter().map(|(n, _)| Ok((n.to_string(), serde_json::json!(address(*n)?)))).collect::<Result<serde_json::Map<_, _>>>()?;
    issue(out, &nodes.map(|(_, name)| name))?;
    for (n, name) in nodes {
        let dir = std::fs::canonicalize(out.join(name))?;
        let config = serde_json::json!({"node": n, "data": dir.join("data"), "listen": address(n)?, "tls_dir": dir, "members": members});
        write_new(&dir.join("cluster.json"), &serde_json::to_string_pretty(&config)?)?;
        println!("fmsd monitor --cluster {}", dir.join("cluster.json").display());
    }
    Ok(())
}

/// For `fmsd monitor --msb`: an msb.json naming the lab peer as destination, the controller's
/// identity for both directions and its content-signing pair.
fn commissioned(out: &Path) -> Result<()> {
    let dir = std::fs::canonicalize(out.join("controller"))?;
    let at = |f: &str| dir.join(f).display().to_string();
    let config = serde_json::json!({
        "destination": "https://127.0.0.1:8791",
        "identity": {"cert": at("cert.pem"), "key": at("key.pem")},
        "trust": [at("ca.pem")],
        "signing": {"cert": at("signing.pem"), "key": at("signing.key")},
        "callback": {
            "listen": "127.0.0.1:8792",
            "origin": "https://controller.localhost:8792",
            "identity": {"cert": at("cert.pem"), "key": at("key.pem")},
            "trust": [at("ca.pem")]
        },
        "max_attempts": 3
    });
    write_new(&dir.join("msb.json"), &serde_json::to_string_pretty(&config)?)?;
    Ok(())
}

/// One leaf per role under one fresh issuer, each directory with its key, certificate and issuer,
/// and, for two roles, the peer's certificate.
pub(crate) fn issue(out: &Path, roles: &[&str]) -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let mut params = CertificateParams::new(Vec::new())?;
    params.distinguished_name.push(DnType::CommonName, "FMS development issuer");
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    params.not_before = now - Duration::minutes(1);
    params.not_after = now + Duration::days(1);
    let signing_key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let ca = params.self_signed(&signing_key)?;
    let content = roles == ["controller", "msb"];
    let signers = if content {
        roles.iter().map(|role| content_signer(ca.der(), &signing_key, &format!("{role} content signing"))).collect::<Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let issuer = Issuer::new(params, signing_key);
    let leaves = roles.iter().map(|role| leaf(role, &issuer, now)).collect::<Result<Vec<_>>>()?;
    private_dir(out).map_err(|err| format!("cannot create new identity directory: {err}"))?;
    for (i, (name, (cert, key))) in roles.iter().zip(&leaves).enumerate() {
        let dir = out.join(name);
        private_dir(&dir)?;
        write_new(&dir.join("key.pem"), &key.serialize_pem())?;
        write_new(&dir.join("cert.pem"), &cert.pem())?;
        if let ([_, _], Some((peer, _))) = (leaves.as_slice(), leaves.get(1 - i.min(1))) {
            write_new(&dir.join("peer.pem"), &peer.pem())?;
        }
        write_new(&dir.join("ca.pem"), &ca.pem())?;
    }
    for (name, (cert, key)) in roles.iter().zip(&signers) {
        write_new(&out.join(name).join("signing.pem"), cert)?;
        write_new(&out.join(name).join("signing.key"), key)?;
    }
    if content {
        commissioned(out)?;
        println!("fmsd monitor --msb {}", out.join("controller").join("msb.json").display());
    }
    println!("Created 24-hour development identities in {}: {}", out.display(), roles.join(", "));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controller_gets_a_commissioned_sender_configuration() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let out = temp.path().join("ids");
        generate(&out)?;
        let config = fms_adapters::msb::client::MsbConfig::load(&out.join("controller").join("msb.json"))?;
        assert_eq!(config.destination, "https://127.0.0.1:8791");
        fms_adapters::msb::client::Sender::new(&config)?;
        fms_adapters::msb::client::callback_tls(&config.callback)?;
        Ok(())
    }
}
