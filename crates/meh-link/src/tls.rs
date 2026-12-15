//! TLS with certificates that are remembered rather than issued (T1, T3).
//!
//! A gateway makes its own certificate. Everything that pairs with it remembers
//! that certificate's fingerprint, and refuses any other from then on.

use crate::{keys::write_private, pairing::Fingerprint};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig,
    SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, WebPkiSupportedAlgorithms, aws_lc_rs, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    version::TLS13,
};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::Path,
    sync::{Arc, OnceLock},
};

pub fn fingerprint(certificate: &CertificateDer<'_>) -> Fingerprint {
    Sha256::digest(certificate.as_ref()).into()
}

pub struct GatewayCertificate {
    certificate: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
}

impl GatewayCertificate {
    pub fn generate() -> io::Result<Self> {
        let key = rcgen::KeyPair::generate().map_err(io::Error::other)?;
        // The name isn't checked. The fingerprint is what identifies a gateway.
        let mut params = rcgen::CertificateParams::new(vec!["gateway.meh".to_owned()])
            .map_err(io::Error::other)?;
        params.not_before = rcgen::date_time_ymd(2025, 1, 1);
        params.not_after = rcgen::date_time_ymd(2125, 1, 1);
        let certificate = params.self_signed(&key).map_err(io::Error::other)?;
        let key = PrivatePkcs8KeyDer::from(key.serialize_der()).into();
        Ok(Self {
            certificate: certificate.der().clone(),
            key,
        })
    }

    /// Read it from `dir`, making one the first time.
    pub fn load_or_create(dir: &Path) -> io::Result<Self> {
        let (certificate_path, key_path) = (dir.join("gateway.crt"), dir.join("gateway.key"));
        match (fs::read(&certificate_path), fs::read(&key_path)) {
            (Ok(certificate), Ok(key)) => Ok(Self {
                certificate: certificate.into(),
                key: PrivatePkcs8KeyDer::from(key).into(),
            }),
            (Err(a), Err(b))
                if a.kind() == io::ErrorKind::NotFound && b.kind() == io::ErrorKind::NotFound =>
            {
                let new = Self::generate()?;
                write_private(&key_path, new.key.secret_der())?;
                write_private(&certificate_path, new.certificate.as_ref())?;
                Ok(new)
            }
            // Half of it is missing. A new one would lock out every paired device,
            // so that has to be somebody's decision.
            (Err(error), _) | (_, Err(error)) => Err(error),
        }
    }

    pub fn fingerprint(&self) -> Fingerprint {
        fingerprint(&self.certificate)
    }

    pub fn server_config(&self) -> Result<ServerConfig, Error> {
        ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&TLS13])?
            .with_no_client_auth()
            .with_single_cert(vec![self.certificate.clone()], self.key.clone_key())
    }
}

/// An HTTP client for everything that isn't a gateway, trusting what this computer
/// trusts.
pub fn internet() -> reqwest::ClientBuilder {
    // reqwest looks for a process-wide provider here. A second install is refused,
    // and it's the same one anyway.
    let _ = provider().as_ref().clone().install_default();
    reqwest::Client::builder()
}

fn provider() -> Arc<CryptoProvider> {
    static PROVIDER: OnceLock<Arc<CryptoProvider>> = OnceLock::new();
    PROVIDER
        .get_or_init(|| Arc::new(aws_lc_rs::default_provider()))
        .clone()
}

#[derive(Debug)]
enum Trust {
    Pinned(Fingerprint),
    /// Only for pairing: take any certificate, and note which one it was. Pairing
    /// then proves whether it was the right one.
    Noting(Arc<OnceLock<Fingerprint>>),
}

#[derive(Debug)]
struct Verifier {
    trust: Trust,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let seen = fingerprint(certificate);
        let expected = match &self.trust {
            Trust::Pinned(expected) => expected,
            // A second connection in the same pairing must see the same one.
            Trust::Noting(noted) => noted.get_or_init(|| seen),
        };
        if *expected != seen {
            // Not the gateway this device paired with.
            return Err(Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _certificate: &CertificateDer<'_>,
        _signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General("meh only uses TLS 1.3".to_owned()))
    }

    /// Certificates are public, so this is what shows the other side holds the key.
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, certificate, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }

    fn root_hint_subjects(&self) -> Option<&[DistinguishedName]> {
        None
    }
}

fn client(trust: Trust) -> Result<ClientConfig, Error> {
    let provider = provider();
    let algorithms = provider.signature_verification_algorithms;
    Ok(ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Verifier { trust, algorithms }))
        .with_no_client_auth())
}

/// For a gateway this device has paired with.
pub fn pinned(expected: Fingerprint) -> Result<ClientConfig, Error> {
    client(Trust::Pinned(expected))
}

/// For pairing only. The second value is the certificate that was seen, once
/// connected. Send nothing private until pairing has succeeded.
pub fn noting() -> Result<(ClientConfig, Arc<OnceLock<Fingerprint>>), Error> {
    let noted = Arc::new(OnceLock::new());
    Ok((client(Trust::Noting(noted.clone()))?, noted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{ClientConnection, ServerConnection};

    /// Shake hands in memory.
    fn connect(client: ClientConfig, server: ServerConfig) -> Result<(), Error> {
        let name = ServerName::try_from("192.168.1.24").unwrap();
        let mut client = ClientConnection::new(Arc::new(client), name)?;
        let mut server = ServerConnection::new(Arc::new(server))?;
        while client.is_handshaking() || server.is_handshaking() {
            let mut wire = vec![];
            while client.wants_write() {
                client.write_tls(&mut wire).unwrap();
            }
            server.read_tls(&mut wire.as_slice()).unwrap();
            server.process_new_packets()?;
            let mut wire = vec![];
            while server.wants_write() {
                server.write_tls(&mut wire).unwrap();
            }
            client.read_tls(&mut wire.as_slice()).unwrap();
            client.process_new_packets()?;
        }
        Ok(())
    }

    #[test]
    fn only_the_paired_gateway_is_trusted() {
        let (ours, other) = (
            GatewayCertificate::generate().unwrap(),
            GatewayCertificate::generate().unwrap(),
        );
        let pin = || pinned(ours.fingerprint()).unwrap();
        assert_eq!(connect(pin(), ours.server_config().unwrap()), Ok(()));
        assert!(connect(pin(), other.server_config().unwrap()).is_err());
    }

    #[test]
    fn a_copied_certificate_is_no_use_without_its_key() {
        let (ours, other) = (
            GatewayCertificate::generate().unwrap(),
            GatewayCertificate::generate().unwrap(),
        );
        // rustls refuses to serve a mismatched pair, so build one that lies.
        let signer = aws_lc_rs::sign::any_supported_type(&other.key).unwrap();
        let lying = rustls::sign::CertifiedKey::new(vec![ours.certificate.clone()], signer);
        let server = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(lying)));
        assert!(connect(pinned(ours.fingerprint()).unwrap(), server).is_err());
    }

    #[test]
    fn pairing_notes_the_certificate_it_saw() {
        let ours = GatewayCertificate::generate().unwrap();
        let (client, noted) = noting().unwrap();
        connect(client.clone(), ours.server_config().unwrap()).unwrap();
        assert_eq!(noted.get(), Some(&ours.fingerprint()));
        let other = GatewayCertificate::generate().unwrap();
        assert!(
            connect(client, other.server_config().unwrap()).is_err(),
            "it can't change midway"
        );
    }

    #[test]
    fn the_certificate_is_kept_and_never_half_replaced() {
        let dir = std::env::temp_dir().join(format!("meh-tls-{}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let first = GatewayCertificate::load_or_create(&dir)
            .unwrap()
            .fingerprint();
        assert_eq!(
            GatewayCertificate::load_or_create(&dir)
                .unwrap()
                .fingerprint(),
            first
        );
        fs::remove_file(dir.join("gateway.key")).unwrap();
        assert!(GatewayCertificate::load_or_create(&dir).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
