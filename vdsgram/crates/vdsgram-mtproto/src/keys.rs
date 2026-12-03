//! The RSA public keys of Telegram's servers.
//!
//! A client has to know at least one server key to start the key exchange;
//! the server tells which key it used by sending fingerprints, and the
//! handshake picks the first offered fingerprint that is known here.
//!
//! Keys rotate. [`builtin_keys`] is only the compiled-in fallback: the
//! handshake accepts any list of keys, so a client can add or replace them at
//! runtime (from a signed configuration update, for example) without a
//! rebuild.

use crate::rsa::RsaPublicKey;

/// Fingerprint of the key used by the test servers.
pub const TEST_KEY_FINGERPRINT: i64 = 0xb258_98df_208d_2603u64 as i64;
/// Fingerprint of the key used by the production servers.
pub const PROD_KEY_FINGERPRINT: i64 = 0xd09d_1d85_de64_fd85u64 as i64;

/// Public exponent of every server key.
pub const PUBLIC_EXPONENT: u64 = 65537;

const TEST_MODULUS: &str = concat!(
    "c8c11d635691fac091dd9489aedced2932aa8a0bcefef05fa800892d9b52ed03",
    "200865c9e97211cb2ee6c7ae96d3fb0e15aeffd66019b44a08a240cfdd2868a8",
    "5e1f54d6fa5deaa041f6941ddf302690d61dc476385c2fa655142353cb4e4b59",
    "f6e5b6584db76fe8b1370263246c010c93d011014113ebdf987d093f9d37c2be",
    "48352d69a1683f8f6e6c2167983c761e3ab169fde5daaa12123fa1beab621e4d",
    "a5935e9c198f82f35eae583a99386d8110ea6bd1abb0f568759f62694419ea5f",
    "69847c43462abef858b4cb5edc84e7b9226cd7bd7e183aa974a712c079dde85b",
    "9dc063b8a5c08e8f859c0ee5dcd824c7807f20153361a7f63cfd2a433a1be7f5",
);

const PROD_MODULUS: &str = concat!(
    "e8bb3305c0b52c6cf2afdf7637313489e63e05268e5badb601af417786472e5f",
    "93b85438968e20e6729a301c0afc121bf7151f834436f7fda680847a66bf64ac",
    "cec78ee21c0b316f0edafe2f41908da7bd1f4a5107638eeb67040ace472a14f9",
    "0d9f7c2b7def99688ba3073adb5750bb02964902a359fe745d8170e36876d4fd",
    "8a5d41b2a76cbff9a13267eb9580b2d06d10357448d20d9da2191cb5d8c93982",
    "961cdfdeda629e37f1fb09a0722027696032fe61ed663db7a37f6f263d370f69",
    "db53a0dc0a1748bdaaff6209d5645485e6e001d1953255757e4b8e42813347b1",
    "1da6ab500fd0ace7e6dfa3736199ccaf9397ed0745a427dcfa6cd67bcb1acff3",
);

/// The key of the test servers (`0xb25898df208d2603`).
pub fn test_key() -> RsaPublicKey {
    RsaPublicKey::from_hex(TEST_MODULUS, PUBLIC_EXPONENT).expect("built-in test modulus is valid")
}

/// The key of the production servers (`0xd09d1d85de64fd85`).
pub fn prod_key() -> RsaPublicKey {
    RsaPublicKey::from_hex(PROD_MODULUS, PUBLIC_EXPONENT).expect("built-in production modulus is valid")
}

/// Both compiled-in keys, in the order the reference client uses.
pub fn builtin_keys() -> Vec<RsaPublicKey> {
    vec![test_key(), prod_key()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_expected_fingerprints() {
        assert_eq!(test_key().fingerprint(), TEST_KEY_FINGERPRINT);
        assert_eq!(prod_key().fingerprint(), PROD_KEY_FINGERPRINT);
        assert_ne!(test_key(), prod_key());
    }

    #[test]
    fn builtin_list_is_complete() {
        let keys = builtin_keys();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].fingerprint(), TEST_KEY_FINGERPRINT);
        assert_eq!(keys[1].fingerprint(), PROD_KEY_FINGERPRINT);
    }
}

/// A throwaway 2048 bit key pair. It exists only for the tests of this crate
/// (the simulated server needs the private key); it protects nothing.
#[cfg(test)]
pub(crate) mod test_pair {
    use super::*;
    use crate::rsa::RsaPrivateKey;
    use vdsgram_crypto::BigUint;

    const P: &str = "dcc98cb8b83038f1ff6bd17ad52d81890eb1ad50e74bb5ccb8b2de9202520eef4af0efe68a775a0fa2e43043290bea6eeed3fef1bb2cf7183e40789ca5d1e5a3703c05d6aa15cdb4d36b7f04032f7dac53f134a61a2be8f57803c57389e27a2e1ef247c19767ec6d6a4578396b0688ac23468cd171a97a26118624e1142f2c19";
    const Q: &str = "d372b59c96009f2f1345f887ed3801b5b0ac6587d226cb09beebb1e78421b49dbc16c4b4e04f9b6225f5d17c20192ce9165f7dbf89b25829edfc74a43a9baae2e36aa858bcc49e75e6a9a033f9e96d053a76b33083de75bb0c9ed1c39c9f20fa85380aaf78efe4886480ff07af457a605f5ebc15a191812e416864e4a5c40701";
    const N: &str = "b65d0d5e76c0c0f12ae2888515c12452fe65f3b6fa1f351c3296a4730871ae5dccd6737dc6c833fa2679687d4bc492759692cdacc73c35bd72fecd18623ab7e4d49749640a03e1fb7edd1de0e0aabb2ef1bbbcd3e3d92e9d514d542b2b3f237c4bd34b2fe7019b3a86470ffdd3ae23da9a783104634769afca1b97da161308d56ccc03ebd59cafc3d439858b4c9d69bf5a1b335cc4bbed81c8e6f713246146fd06168c80ba29c19937a50825e013e89e44fe96e00666132e2cf4a2cf6076d924380b1bb9f71c070cc20ed914c63b85e26027ce61397a5736e8158188dfbff2dc853247dbebfe2018427d49f88a5543678c9c7e235ebddc4cb543323c3e87db19";
    const D: &str = "a1a9e81a20084c82ff53875703ac0ef98c10f176fa510412153eba5647dc0f8993f760b6d5abd17826f7660bfd492bd51640da181b1f633ca95efc8e6b3646a3935af272bef626357f87a1df230bf7986c2fd3fbbb7762fd8f7f8fe81d1481eec481719beb9bdef288eb22601071c5d31b3105b33017b4b763e206420d639e65a63982926146d708afac1631bae6476f26be16bf380a454db2670e9d8c056c89b280842002ba40e58c306b6232d74faa890f120cf4fef55c985e43932a2a10b7f82a977948dcffe2f4d30b5390f31ec4ae8d026149de7f611374620944c0e19ad318ed1567d70d3c2b7c9d5c84f38e9ba640026f8b39611a9081203ec0d5d001";

    pub fn public() -> RsaPublicKey {
        RsaPublicKey::new(
            BigUint::from_hex(N).unwrap(),
            BigUint::from_u64(PUBLIC_EXPONENT),
        )
    }

    pub fn private() -> RsaPrivateKey {
        let p = BigUint::from_hex(P).unwrap();
        let q = BigUint::from_hex(Q).unwrap();
        let n = BigUint::from_hex(N).unwrap();
        assert_eq!(p.mul(&q), n, "the test key pair is inconsistent");
        RsaPrivateKey::new(n, BigUint::from_hex(D).unwrap())
    }
}
