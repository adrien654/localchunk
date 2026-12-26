//! Réglages réseau communs à l'hôte et à l'invité, et annuaire « code → hôte ».
use crate::code::{Keys, hex, parse_hex32};
use crate::wire::ALPN;
use iroh::address_lookup::{AddrFilter, DnsAddressLookup, EndpointInfo, PkarrError, PkarrPublisher, PkarrRelayClient, PkarrResolver};
use iroh::endpoint::{Connection, QuicTransportConfig, presets};
use iroh::dns::DnsResolver;
use iroh::tls::{CaTlsConfig, default_provider};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayMode, SecretKey};
use n0_error::StackError;
use std::time::Duration;
use url::Url;

const PREFIX: &str = "lc2:";
const TTL: u32 = 30;
/// Coupure réseau repérée en 15 s ; un signe de vie toutes les 5 s garde la box ouverte.
const IDLE: Duration = Duration::from_secs(15);
const KEEP_ALIVE: Duration = Duration::from_secs(5);

/// Réponse de l'annuaire pour un code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    At(EndpointAddr),
    /// L'hôte a retiré sa fiche en s'arrêtant : inutile d'attendre une réponse de son ancienne adresse.
    Offline,
    /// Code jamais annoncé.
    Unknown,
}

#[derive(Clone)]
pub struct Net {
    pkarr: Url,
    public: bool,
    /// Un seul client HTTPS : la connexion à l'annuaire est réutilisée d'une recherche à l'autre.
    directory: PkarrRelayClient,
}

impl Net {
    /// Annuaire et relais publics d'iroh (société n0). Le trafic reste chiffré de bout en bout.
    pub fn public() -> Self {
        Self::new(Url::parse(iroh::address_lookup::N0_DNS_PKARR_RELAY_PROD).expect("adresse constante"), true)
    }

    /// Annuaire local et aucun relais : pour les tests, rien ne sort du PC.
    pub fn local(pkarr: Url) -> Self {
        Self::new(pkarr, false)
    }

    pub(crate) fn is_public(&self) -> bool {
        self.public
    }

    fn new(pkarr: Url, public: bool) -> Self {
        let tls = CaTlsConfig::default().client_config(default_provider()).expect("certificats racine intégrés");
        let directory = PkarrRelayClient::new(pkarr.clone(), tls, DnsResolver::new());
        Self { pkarr, public, directory }
    }

    pub async fn endpoint(&self, seed: &[u8; 32], host: bool) -> Result<Endpoint, String> {
        let transport = QuicTransportConfig::builder()
            // Avant authentification : un seul flux (l'accueil), rien d'autre.
            .max_concurrent_bidi_streams(1u32.into())
            .max_concurrent_uni_streams(0u32.into())
            .datagram_receive_buffer_size(None)
            .max_idle_timeout(Some(IDLE.try_into().map_err(|_| "délai invalide")?))
            .keep_alive_interval(KEEP_ALIVE)
            .stream_receive_window((2u32 << 20).into())
            .receive_window((8u32 << 20).into())
            .send_window(8 << 20)
            .build();
        let mut b = Endpoint::builder(presets::Minimal)
            .secret_key(SecretKey::from_bytes(seed))
            .transport_config(transport)
            .address_lookup(PkarrResolver::builder(self.pkarr.clone()));
        if host {
            // L'annuaire public ne reçoit que le relais, jamais l'adresse IP de l'hôte.
            let filter = if self.public { AddrFilter::relay_only() } else { AddrFilter::unfiltered() };
            b = b.alpns(vec![ALPN.to_vec()]).address_lookup(PkarrPublisher::builder(self.pkarr.clone()).addr_filter(filter));
        }
        b = if self.public {
            b.address_lookup(DnsAddressLookup::n0_dns()).relay_mode(RelayMode::Default)
        } else {
            b.relay_mode(RelayMode::Disabled)
        };
        tokio::time::timeout(Duration::from_secs(10), b.bind()).await.map_err(|_| "délai dépassé")?.map_err(|e| e.to_string())
    }

    /// Publie la fiche signée « ce code mène à cet hôte ». `online = false` : fiche vidée à l'arrêt.
    pub async fn announce(&self, ep: &Endpoint, keys: &Keys, online: bool) -> Result<(), String> {
        let secret = SecretKey::from_bytes(&keys.rendezvous);
        let mut info = EndpointInfo::new(secret.public());
        if online {
            let addr = ep.addr();
            for r in addr.relay_urls() {
                info = info.with_relay_url(r.clone());
            }
            if !self.public {
                info = info.with_ip_addrs(addr.ip_addrs().copied().collect());
            }
            let data = format!("{PREFIX}{}", hex(ep.id().as_bytes())).try_into().map_err(|_| "fiche trop longue")?;
            info = info.with_user_data(Some(data));
        }
        let packet = info.to_pkarr_signed_packet(&secret, TTL).map_err(|e| e.to_string())?;
        let sent = tokio::time::timeout(Duration::from_secs(10), self.directory.publish(&packet)).await;
        sent.map_err(|_| "délai dépassé")?.map_err(|e| e.to_string())
    }

    /// Hôte annoncé pour ce code. Une seule requête donne son identité ET le relais où le joindre.
    pub async fn find(&self, keys: &Keys) -> Result<Found, String> {
        let Some(info) = self.lookup(SecretKey::from_bytes(&keys.rendezvous).public()).await? else { return Ok(Found::Unknown) };
        let host = info.user_data().and_then(|d| d.as_ref().strip_prefix(PREFIX)).and_then(parse_hex32);
        Ok(host.and_then(|h| PublicKey::from_bytes(&h).ok()).map_or(Found::Offline, |host| Found::At(self.address(host, &info))))
    }

    /// Hôte déjà connu (lien, serveur enregistré) : où le joindre maintenant. Sans réponse de l'annuaire,
    /// l'identité seule suffit : la connexion refera la recherche.
    pub async fn locate(&self, host: &[u8; 32]) -> Option<EndpointAddr> {
        let host = PublicKey::from_bytes(host).ok()?;
        Some(match self.lookup(host).await {
            Ok(Some(info)) => self.address(host, &info),
            _ => EndpointAddr::new(host),
        })
    }

    async fn lookup(&self, id: PublicKey) -> Result<Option<EndpointInfo>, String> {
        let r = tokio::time::timeout(Duration::from_secs(10), self.directory.resolve(id)).await.map_err(|_| "délai dépassé")?;
        match r {
            Ok(p) => EndpointInfo::from_pkarr_signed_packet(&p).map(Some).map_err(|e| e.to_string()),
            // Fiche absente : réponse « introuvable » de l'annuaire, à distinguer d'une panne de réseau.
            Err(e) if e.stack().any(|x| matches!(x.downcast_ref(), Some(PkarrError::HttpRequest { status, .. }) if status.as_u16() == 404)) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn address(&self, host: PublicKey, info: &EndpointInfo) -> EndpointAddr {
        let mut addr = EndpointAddr::new(host);
        for r in info.relay_urls() {
            addr = addr.with_relay_url(r.clone());
        }
        if !self.public {
            for ip in info.ip_addrs() {
                addr = addr.with_ip_addr(*ip);
            }
        }
        addr
    }
}

/// Secret propre à cette session TLS, identique des deux côtés et connu d'eux seuls.
pub fn channel(conn: &Connection) -> Result<[u8; 32], String> {
    let mut out = [0u8; 32];
    conn.export_keying_material(&mut out, b"localchunk/v2/channel", b"").map_err(|_| "session sans secret".to_owned())?;
    Ok(out)
}
