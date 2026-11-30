//! X25519MLKEM768 (draft-ietf-tls-ecdhe-mlkem), the hybrid post-quantum key
//! exchange browsers use, for this client's own TLS. rustls's ring backend has no
//! ML-KEM, so this adds the group from the ML-KEM-768 and X25519 code the core
//! already ships, ahead of ring's classical groups. The X25519 half also goes out
//! as its own key share, so a server without the hybrid answers that one, with no
//! extra round trip; a session key recorded today then stays secret against a
//! future quantum computer only where the server picks the hybrid.

use std::sync::Arc;

use plaintext_core::crypto::{kem_key, kem_pk, random, KemKey};
use rustls::crypto::{ActiveKeyExchange, CryptoProvider, SharedSecret, SupportedKxGroup};
use rustls::{Error, NamedGroup, PeerMisbehaved, ProtocolVersion};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

/// ML-KEM-768 ciphertext.
const CT_LEN: usize = 1088;

/// rustls's ring provider with X25519MLKEM768 first.
pub fn provider() -> Arc<CryptoProvider> {
    let mut p = rustls::crypto::ring::default_provider();
    p.kx_groups.insert(0, &X25519MlKem768);
    Arc::new(p)
}

#[derive(Debug)]
struct X25519MlKem768;

struct Active {
    kem: KemKey,
    x: StaticSecret,
    /// Our key share: ML-KEM-768 encapsulation key (1184) ‖ X25519 public key (32).
    share: Vec<u8>,
}

impl SupportedKxGroup for X25519MlKem768 {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let kem = kem_key(&Zeroizing::new(random::<64>()));
        let x = StaticSecret::from(random::<32>());
        let share = [kem_pk(&kem).as_slice(), PublicKey::from(&x).as_bytes()].concat();
        Ok(Box::new(Active { kem, x, share }))
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }

    fn usable_for_version(&self, v: ProtocolVersion) -> bool {
        v == ProtocolVersion::TLSv1_3
    }
}

fn x25519(x: &StaticSecret, peer: &[u8]) -> Result<Zeroizing<[u8; 32]>, Error> {
    let peer: [u8; 32] = peer.try_into().map_err(|_| PeerMisbehaved::InvalidKeyShare)?;
    let ss = x.diffie_hellman(&PublicKey::from(peer));
    if !ss.was_contributory() {
        return Err(PeerMisbehaved::InvalidKeyShare.into());
    }
    Ok(Zeroizing::new(*ss.as_bytes()))
}

impl ActiveKeyExchange for Active {
    /// The server's share is ML-KEM ciphertext (1088) ‖ X25519 public key (32); the
    /// secret is the ML-KEM shared secret ‖ the X25519 one.
    fn complete(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        use ml_kem::Decapsulate;
        if peer.len() != CT_LEN + 32 {
            return Err(PeerMisbehaved::InvalidKeyShare.into());
        }
        let ss_m = Zeroizing::new(self.kem.decapsulate_slice(&peer[..CT_LEN]).map_err(|_| PeerMisbehaved::InvalidKeyShare)?);
        let ss_x = x25519(&self.x, &peer[CT_LEN..])?;
        Ok(SharedSecret::from(&Zeroizing::new([&ss_m[..], &ss_x[..]].concat())[..]))
    }

    fn hybrid_component(&self) -> Option<(NamedGroup, &[u8])> {
        Some((NamedGroup::X25519, &self.share[self.share.len() - 32..]))
    }

    fn complete_hybrid_component(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        Ok(SharedSecret::from(&x25519(&self.x, peer)?[..]))
    }

    fn pub_key(&self) -> &[u8] {
        &self.share
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a server does with our share: encapsulate to the ML-KEM half, X25519
    /// with the other; both sides must end up with ss_ML-KEM ‖ ss_X25519.
    #[test]
    fn round_trip() {
        use ml_kem::{EncapsulationKey, MlKem768};
        let kx = X25519MlKem768.start().unwrap();
        assert_eq!((kx.group(), kx.pub_key().len()), (NamedGroup::X25519MLKEM768, 1184 + 32));
        let ek = EncapsulationKey::<MlKem768>::new(kx.pub_key()[..1184].try_into().unwrap()).unwrap();
        let (ct, ss_m) = ek.encapsulate_deterministic(&random::<32>().into());
        let server = StaticSecret::from(random::<32>());
        let ss_x = server.diffie_hellman(&PublicKey::from(<[u8; 32]>::try_from(&kx.pub_key()[1184..]).unwrap()));
        let (hybrid, classical) = (kx.hybrid_component().map(|(g, k)| (g, k.to_vec())), PublicKey::from(&server));
        assert_eq!(hybrid, Some((NamedGroup::X25519, kx.pub_key()[1184..].to_vec())));
        let ours = kx.complete(&[&ct[..], classical.as_bytes()].concat()).unwrap();
        assert_eq!(ours.secret_bytes(), [&ss_m[..], ss_x.as_bytes()].concat());
        // Truncated or wrong-length shares are refused.
        assert!(X25519MlKem768.start().unwrap().complete(&ct[..]).is_err());
    }
}
