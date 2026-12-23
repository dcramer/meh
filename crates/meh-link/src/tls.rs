use crate::{
    keys::{one_at_a_time, replace_private},
    pairing::Fingerprint,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rcgen::PublicKeyData as _;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, RootCertStore,
    ServerConfig, SignatureScheme,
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

    pub fn load_or_create(dir: &Path) -> io::Result<Self> {
        let (certificate_path, key_path) = (dir.join("gateway.crt"), dir.join("gateway.key"));
        let load = || Self::load(&certificate_path, &key_path);
        if let Ok(Some(kept)) = load() {
            return Ok(kept);
        }
        one_at_a_time(&key_path, || {
            if let Some(kept) = load()? {
                return Ok(kept);
            }
            let new = Self::generate()?;
            replace_private(&key_path, new.key.secret_der())?;
            replace_private(&certificate_path, new.certificate.as_ref())?;
            Ok(new)
        })
    }

    fn load(certificate: &Path, key: &Path) -> io::Result<Option<Self>> {
        match (fs::read(certificate), fs::read(key)) {
            (Ok(certificate), Ok(key)) => Ok(Some(Self {
                certificate: certificate.into(),
                key: PrivatePkcs8KeyDer::from(key).into(),
            })),
            (Err(a), Err(b))
                if a.kind() == io::ErrorKind::NotFound && b.kind() == io::ErrorKind::NotFound =>
            {
                Ok(None)
            }
            (Err(error), _) | (_, Err(error)) => Err(error),
        }
    }

    pub fn fingerprint(&self) -> Fingerprint {
        fingerprint(&self.certificate)
    }

    pub fn pin(&self) -> io::Result<String> {
        let key = rcgen::KeyPair::try_from(&self.key).map_err(io::Error::other)?;
        let public = Sha256::digest(key.subject_public_key_info());
        Ok(format!("sha256//{}", STANDARD.encode(public)))
    }

    pub fn server_config(&self) -> Result<ServerConfig, Error> {
        ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&TLS13])?
            .with_no_client_auth()
            .with_single_cert(vec![self.certificate.clone()], self.key.clone_key())
    }
}

pub fn internet() -> reqwest::ClientBuilder {
    let _ = provider().as_ref().clone().install_default();
    reqwest::Client::builder()
}

pub fn trusted_here() -> Vec<CertificateDer<'static>> {
    let found = rustls_native_certs::load_native_certs();
    for error in &found.errors {
        tracing::warn!(%error, "couldn't read some of this computer's certificates");
    }
    found.certs
}

pub fn trusting_only(roots: &[CertificateDer<'static>]) -> reqwest::ClientBuilder {
    let mut readable = RootCertStore::empty();
    let roots = roots.iter().filter_map(|root| {
        let certificate = reqwest::Certificate::from_der(root).ok()?;
        readable.add(root.clone()).ok().map(|()| certificate)
    });
    internet().tls_certs_only(roots.collect::<Vec<_>>())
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
            Trust::Noting(noted) => noted.get_or_init(|| seen),
        };
        if *expected != seen {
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

pub fn pinned(expected: Fingerprint) -> Result<ClientConfig, Error> {
    client(Trust::Pinned(expected))
}

pub fn noting() -> Result<(ClientConfig, Arc<OnceLock<Fingerprint>>), Error> {
    let noted = Arc::new(OnceLock::new());
    Ok((client(Trust::Noting(noted.clone()))?, noted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{ClientConnection, ServerConnection};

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

    fn signed_by_a_stranger(issuer_is_at: &str) -> (CertificateDer<'static>, ServerConfig) {
        let of_root = rcgen::KeyPair::generate().unwrap();
        let mut root = rcgen::CertificateParams::new(vec![]).unwrap();
        root.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let its = root.self_signed(&of_root).unwrap().der().clone();
        let issuer = rcgen::Issuer::new(root, of_root);
        let key = rcgen::KeyPair::generate().unwrap();
        let mut site = rcgen::CertificateParams::new(vec!["acme.dev".to_owned()]).unwrap();
        let place = issuer_is_at.as_bytes();
        let ca_issuers = [6, 8, 43, 6, 1, 5, 5, 7, 48, 2, 0x86, place.len() as u8];
        let inside = [&ca_issuers, place].concat();
        let one = [&[0x30, inside.len() as u8], inside.as_slice()].concat();
        let all = [&[0x30, one.len() as u8], one.as_slice()].concat();
        let where_its_issuer_is = [1, 3, 6, 1, 5, 5, 7, 1, 1];
        let extension = rcgen::CustomExtension::from_oid_content(&where_its_issuer_is, all);
        site.custom_extensions = vec![extension];
        let site = site.signed_by(&key, &issuer).unwrap();
        let key = PrivatePkcs8KeyDer::from(key.serialize_der()).into();
        let server = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![site.der().clone()], key)
            .unwrap();
        (its, server)
    }

    async fn served(server: ServerConfig) -> std::net::SocketAddr {
        use axum::{Router, routing::get};
        let site = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = crate::listen::encrypt(site, Arc::new(server).into(), None).unwrap();
        let at = site.address;
        let router = Router::new().route("/", get(async || "hello"));
        tokio::spawn(async move { axum::serve(site, router).await.unwrap() });
        at
    }

    async fn is_trusted(at: std::net::SocketAddr, http: reqwest::ClientBuilder) -> bool {
        let http = http.resolve("acme.dev", at).no_proxy().build().unwrap();
        let asked = http.get(format!("https://acme.dev:{}/", at.port()));
        asked.send().await.is_ok()
    }

    #[tokio::test]
    async fn a_certificate_is_checked_without_asking_anybody() {
        let issuer = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        issuer.set_nonblocking(true).unwrap();
        let issuer_is_at = format!("http://{}/root.der", issuer.local_addr().unwrap());
        let (root, server) = signed_by_a_stranger(&issuer_is_at);
        let at = served(server).await;
        let unreadable = CertificateDer::from(vec![1, 2, 3]);
        assert!(is_trusted(at, trusting_only(&[unreadable, root])).await);
        assert!(!is_trusted(at, trusting_only(&[])).await);
        let asked = issuer.accept();
        assert_eq!(asked.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_system_is_never_left_to_check_a_certificate() {
        const ALONE: &str = "MEH_TEST_HAS_ITS_OWN_ROOTS";
        let own = "tls::tests::the_system_is_never_left_to_check_a_certificate";
        if std::env::var_os(ALONE).is_none() {
            let folder = meh_testing::Folder::new();
            let mut again = std::process::Command::new(std::env::current_exe().unwrap());
            again.args(["--exact", own]).env(ALONE, "yes");
            let ended = again
                .env("SSL_CERT_FILE", folder.join("roots.pem"))
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&ended.stdout);
            assert!(
                ended.status.success() && said.contains("1 passed"),
                "{said}"
            );
            return;
        }
        let (root, server) = signed_by_a_stranger("http://127.0.0.1:1/");
        let pem = STANDARD.encode(&root);
        let pem = format!("-----BEGIN CERTIFICATE-----\n{pem}\n-----END CERTIFICATE-----\n");
        fs::write(std::env::var_os("SSL_CERT_FILE").unwrap(), pem).unwrap();
        let at = served(server).await;
        assert!(is_trusted(at, internet()).await, "the system trusts it");
        assert!(
            is_trusted(at, trusting_only(&trusted_here())).await,
            "and so do we"
        );
        assert!(!is_trusted(at, trusting_only(&[])).await);
    }

    #[test]
    fn a_copied_certificate_is_no_use_without_its_key() {
        let (ours, other) = (
            GatewayCertificate::generate().unwrap(),
            GatewayCertificate::generate().unwrap(),
        );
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
    fn whoever_asks_at_the_same_time_gets_the_same_certificate() {
        let dir = meh_testing::Folder::new();
        let made = crate::keys::at_once(|| GatewayCertificate::load_or_create(&dir).unwrap());
        let kept = GatewayCertificate::load_or_create(&dir).unwrap();
        assert!(kept.server_config().is_ok());
        assert!(
            made.iter()
                .all(|one| one.fingerprint() == kept.fingerprint())
        );
    }

    #[test]
    fn the_certificate_is_kept_and_never_half_replaced() {
        let dir = meh_testing::Folder::new();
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
    }
}
