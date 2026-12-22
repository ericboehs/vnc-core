use super::*;
use des::cipher::{BlockEncrypt, KeyInit};

impl Profile {
    pub(super) fn validate(&self) -> Result<(), Failure> {
        match self {
            Self::VncPassword(secret) if secret.is_empty() || secret.contains(&0) => {
                Err(Failure::Credentials)
            }
            _ => Ok(()),
        }
    }
}

// RFC 6143, 7.2.2. Each byte of the key is reversed: verified erratum 4951.
pub(super) fn password(profile: Profile, challenge: Vec<u8>) -> Result<Packet, Failure> {
    let Profile::VncPassword(secret) = profile else {
        return Err(Failure::Protocol);
    };
    let mut key = Zeroizing::new([0u8; 8]);
    for (octet, byte) in key.iter_mut().zip(secret.iter()) {
        *octet = byte.reverse_bits();
    }
    let cipher = des::Des::new((&*key).into());
    let mut packet = Packet(Zeroizing::new(challenge));
    for block in packet.0.as_chunks_mut::<8>().0 {
        cipher.encrypt_block(block.into());
    }
    Ok(packet)
}

impl<E: Extension> Client<E> {
    pub(super) fn take_profile(&mut self) -> Profile {
        std::mem::replace(&mut self.config.profile, Profile::Desktop)
    }
}
