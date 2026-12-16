//! One pinned certificate per peer. First pairing requires comparing device codes locally.
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, sync::Arc};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        ClientConfig, RootCertStore, ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
        server::WebPkiClientVerifier,
    },
};

#[derive(Serialize, Deserialize)]
pub struct Identity {
    pub cert: String,
    key: String,
}

pub fn fingerprint(cert: &str) -> String {
    Sha256::digest(cert.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Identity {
    pub fn load(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join("identity.json");
        if !path.try_exists()? {
            let rcgen::CertifiedKey { cert, key_pair } =
                rcgen::generate_simple_self_signed(vec!["aib.local".into()])?;
            let id = Self {
                cert: STANDARD.encode(cert.der()),
                key: STANDARD.encode(key_pair.serialize_der()),
            };
            let tmp = dir.join(format!("key-{}.tmp", std::process::id()));
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&tmp)?;
            std::io::Write::write_all(&mut file, &serde_json::to_vec(&id)?)?;
            file.sync_all()?;
            drop(file);
            let result = fs::hard_link(&tmp, &path);
            fs::remove_file(&tmp)?;
            if let Err(e) = result {
                ensure!(
                    e.kind() == std::io::ErrorKind::AlreadyExists,
                    "identity storage"
                );
            }
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    pub fn id(&self) -> String {
        fingerprint(&self.cert)
    }
    fn chain(&self) -> Result<Vec<CertificateDer<'static>>> {
        Ok(vec![CertificateDer::from(STANDARD.decode(&self.cert)?)])
    }
    fn private(&self) -> Result<PrivateKeyDer<'static>> {
        Ok(PrivatePkcs8KeyDer::from(STANDARD.decode(&self.key)?).into())
    }
    pub fn acceptor(&self, allowed: Option<&str>) -> Result<TlsAcceptor> {
        let base = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()?;
        let cfg = match allowed {
            Some(peer) => base.with_client_cert_verifier(
                WebPkiClientVerifier::builder_with_provider(Arc::new(roots(peer)?), provider())
                    .build()?,
            ),
            None => base.with_no_client_auth(),
        }
        .with_single_cert(self.chain()?, self.private()?)?;
        Ok(TlsAcceptor::from(Arc::new(cfg)))
    }
    pub fn connector(&self, cert: &str) -> Result<TlsConnector> {
        Ok(TlsConnector::from(Arc::new(
            ClientConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions()?
                .with_root_certificates(roots(cert)?)
                .with_client_auth_cert(self.chain()?, self.private()?)?,
        )))
    }
}
fn roots(cert: &str) -> Result<RootCertStore> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(STANDARD.decode(cert)?))?;
    Ok(roots)
}
use tokio_rustls::rustls::crypto::{CryptoProvider, ring};
fn provider() -> Arc<CryptoProvider> {
    Arc::new(ring::default_provider())
}

use aib_protocol::{Reply, Request};
use std::{net::SocketAddr, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
pub mod discovery;

#[derive(Serialize, Deserialize)]
pub enum Message {
    Pair(String),
    Run(Request),
    Revoke,
}
#[derive(Serialize, Deserialize)]
pub enum Answer {
    Paired,
    Reply(Reply),
    Revoked,
    Denied,
}

pub fn lan(addr: SocketAddr) -> bool {
    matches!(addr,SocketAddr::V4(v) if v.port()>0 && (v.ip().is_private()||v.ip().is_loopback()))
}

pub async fn send<S: AsyncWrite + Unpin, T: Serialize>(io: &mut S, value: &T) -> Result<()> {
    let data = serde_json::to_vec(value)?;
    ensure!(data.len() <= 8 * 1024 * 1024);
    io.write_u32(data.len() as u32).await?;
    io.write_all(&data).await?;
    io.flush().await?;
    Ok(())
}

pub async fn receive<S: AsyncRead + Unpin, T: serde::de::DeserializeOwned>(
    io: &mut S,
    limit: u32,
) -> Result<T> {
    let len = io.read_u32().await?;
    ensure!(len > 0 && len <= limit, "invalid frame size");
    let mut data = vec![0; len as usize];
    io.read_exact(&mut data).await?;
    Ok(serde_json::from_slice(&data)?)
}

pub async fn exchange(
    me: &Identity,
    addr: SocketAddr,
    expected: &str,
    message: &Message,
) -> Result<Answer> {
    ensure!(lan(addr), "LAN IPv4 required");
    let mut tls = timeout(Duration::from_secs(5), async {
        let mut stream = TcpStream::connect(addr).await?;
        let cert: String = receive(&mut stream, 4096).await?;
        ensure!(fingerprint(&cert) == expected, "node identity mismatch");
        let connector = me.connector(&cert)?;
        let tls = connector.connect("aib.local".try_into()?, stream).await?;
        let (_, session) = tls.get_ref();
        ensure!(
            session
                .peer_certificates()
                .and_then(|chain| chain.first())
                .is_some_and(|c| STANDARD.encode(c) == cert),
            "pin mismatch"
        );
        Ok::<_, anyhow::Error>(tls)
    })
    .await??;
    timeout(Duration::from_secs(65), async {
        send(&mut tls, message).await?;
        receive(&mut tls, 8 * 1024 * 1024).await
    })
    .await?
}

pub fn valid_pin(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

pub fn pair_code(gateway: &str, node: &str) -> String {
    fingerprint(&format!("aib-pair-v1/{gateway}/{node}"))[..12].to_owned()
}
