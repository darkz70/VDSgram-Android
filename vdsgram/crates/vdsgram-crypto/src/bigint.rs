//! Minimal unsigned big integer arithmetic, enough for MTProto Diffie-Hellman
//! and RSA (modular exponentiation with 2048-bit operands).
//!
//! Values are stored as little-endian `u64` limbs with no trailing zero limbs
//! (zero is the empty vector).

use core::cmp::Ordering;

/// Arbitrary precision unsigned integer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BigUint {
    limbs: Vec<u64>,
}

fn normalize(limbs: &mut Vec<u64>) {
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
}

impl Default for BigUint {
    fn default() -> Self {
        Self::zero()
    }
}

impl BigUint {
    pub fn zero() -> Self {
        BigUint { limbs: Vec::new() }
    }

    pub fn one() -> Self {
        BigUint { limbs: vec![1] }
    }

    pub fn from_u64(v: u64) -> Self {
        let mut limbs = vec![v];
        normalize(&mut limbs);
        BigUint { limbs }
    }

    fn from_limbs(mut limbs: Vec<u64>) -> Self {
        normalize(&mut limbs);
        BigUint { limbs }
    }

    /// Parses a big-endian byte string.
    pub fn from_bytes_be(bytes: &[u8]) -> Self {
        let mut limbs = Vec::with_capacity(bytes.len() / 8 + 1);
        let mut i = bytes.len();
        while i >= 8 {
            let mut chunk = [0u8; 8];
            chunk.copy_from_slice(&bytes[i - 8..i]);
            limbs.push(u64::from_be_bytes(chunk));
            i -= 8;
        }
        if i > 0 {
            let mut chunk = [0u8; 8];
            chunk[8 - i..].copy_from_slice(&bytes[..i]);
            limbs.push(u64::from_be_bytes(chunk));
        }
        BigUint::from_limbs(limbs)
    }

    /// Parses a hexadecimal string (no `0x` prefix, an odd length is allowed).
    pub fn from_hex(s: &str) -> Option<Self> {
        if s.is_empty() {
            return Some(Self::zero());
        }
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2 + 1);
        let mut i = 0;
        if bytes.len() % 2 == 1 {
            let d = hex_val(bytes[0])?;
            out.push(d);
            i = 1;
        }
        while i + 1 < bytes.len() {
            let hi = hex_val(bytes[i])?;
            let lo = hex_val(bytes[i + 1])?;
            out.push((hi << 4) | lo);
            i += 2;
        }
        Some(Self::from_bytes_be(&out))
    }

    /// Big-endian bytes, left padded with zeros to exactly `len` bytes.
    ///
    /// Panics if the value does not fit into `len` bytes.
    pub fn to_bytes_be(&self, len: usize) -> Vec<u8> {
        let mut out = vec![0u8; len];
        let mut pos = len;
        for &limb in &self.limbs {
            for b in limb.to_be_bytes().iter().rev() {
                assert!(pos > 0, "BigUint does not fit into {} bytes", len);
                pos -= 1;
                out[pos] = *b;
            }
        }
        out
    }

    /// Big-endian bytes without leading zeros (zero becomes `[0]`).
    pub fn to_bytes_be_minimal(&self) -> Vec<u8> {
        if self.is_zero() {
            return vec![0];
        }
        let full = self.to_bytes_be(self.limbs.len() * 8);
        let first = full.iter().position(|&b| b != 0).unwrap_or(full.len() - 1);
        full[first..].to_vec()
    }

    pub fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    /// Number of significant bits (0 for zero).
    pub fn bits(&self) -> usize {
        match self.limbs.last() {
            None => 0,
            Some(&top) => (self.limbs.len() - 1) * 64 + (64 - top.leading_zeros() as usize),
        }
    }

    /// Bit `i` (0 is the least significant bit).
    pub fn bit(&self, i: usize) -> bool {
        let limb = i / 64;
        limb < self.limbs.len() && (self.limbs[limb] >> (i % 64)) & 1 == 1
    }

    pub fn add(&self, other: &Self) -> Self {
        let n = self.limbs.len().max(other.limbs.len());
        let mut out = Vec::with_capacity(n + 1);
        let mut carry = 0u64;
        for i in 0..n {
            let a = self.limbs.get(i).copied().unwrap_or(0);
            let b = other.limbs.get(i).copied().unwrap_or(0);
            let (s1, c1) = a.overflowing_add(b);
            let (s2, c2) = s1.overflowing_add(carry);
            out.push(s2);
            carry = (c1 as u64) + (c2 as u64);
        }
        if carry != 0 {
            out.push(carry);
        }
        BigUint::from_limbs(out)
    }

    /// `self - other`, or `None` if `self < other`.
    pub fn checked_sub(&self, other: &Self) -> Option<Self> {
        if self < other {
            return None;
        }
        let mut out = Vec::with_capacity(self.limbs.len());
        let mut borrow = 0u64;
        for i in 0..self.limbs.len() {
            let a = self.limbs[i];
            let b = other.limbs.get(i).copied().unwrap_or(0);
            let (d1, b1) = a.overflowing_sub(b);
            let (d2, b2) = d1.overflowing_sub(borrow);
            out.push(d2);
            borrow = (b1 as u64) + (b2 as u64);
        }
        Some(BigUint::from_limbs(out))
    }

    /// `self - other`. Panics if `self < other`.
    pub fn sub(&self, other: &Self) -> Self {
        self.checked_sub(other).expect("BigUint subtraction underflow")
    }

    pub fn mul(&self, other: &Self) -> Self {
        if self.is_zero() || other.is_zero() {
            return Self::zero();
        }
        let n = other.limbs.len();
        let mut out = vec![0u64; self.limbs.len() + n];
        for (i, &a) in self.limbs.iter().enumerate() {
            let mut carry = 0u128;
            for (j, &b) in other.limbs.iter().enumerate() {
                let t = (a as u128) * (b as u128) + (out[i + j] as u128) + carry;
                out[i + j] = t as u64;
                carry = t >> 64;
            }
            out[i + n] = carry as u64;
        }
        BigUint::from_limbs(out)
    }

    /// Quotient and remainder (Knuth algorithm D). Panics on a zero divisor.
    pub fn div_rem(&self, divisor: &Self) -> (Self, Self) {
        assert!(!divisor.is_zero(), "BigUint division by zero");
        let n = divisor.limbs.len();
        let m_len = self.limbs.len();
        if m_len < n {
            return (Self::zero(), self.clone());
        }
        if n == 1 {
            let (q, r) = div_rem_small(&self.limbs, divisor.limbs[0]);
            let mut r_limbs = vec![r];
            normalize(&mut r_limbs);
            return (BigUint::from_limbs(q), BigUint { limbs: r_limbs });
        }

        let shift = divisor.limbs[n - 1].leading_zeros();
        let v = shl_limbs(&divisor.limbs, shift);
        debug_assert_eq!(v.len(), n);
        let mut u = shl_limbs(&self.limbs, shift);
        u.resize(m_len + 1, 0);
        let m = m_len - n;
        let mut q = vec![0u64; m + 1];
        let v_top = v[n - 1] as u128;
        let v_second = v[n - 2] as u128;

        for j in (0..=m).rev() {
            let top = ((u[j + n] as u128) << 64) | (u[j + n - 1] as u128);
            let mut qhat = top / v_top;
            let mut rhat = top % v_top;
            // Short-circuit evaluation keeps `qhat * v_second` below 2^128.
            while qhat >= (1u128 << 64)
                || qhat * v_second > ((rhat << 64) | (u[j + n - 2] as u128))
            {
                qhat -= 1;
                rhat += v_top;
                if rhat >= (1u128 << 64) {
                    break;
                }
            }

            // u[j..=j+n] -= qhat * v
            let mut carry = 0u128;
            let mut borrow = 0u128;
            for i in 0..n {
                let p = qhat * (v[i] as u128) + carry;
                carry = p >> 64;
                let sub = (p & 0xFFFF_FFFF_FFFF_FFFF) + borrow;
                let cur = u[i + j] as u128;
                if cur >= sub {
                    u[i + j] = (cur - sub) as u64;
                    borrow = 0;
                } else {
                    u[i + j] = (cur + (1u128 << 64) - sub) as u64;
                    borrow = 1;
                }
            }
            let sub = carry + borrow;
            let cur = u[j + n] as u128;
            if cur >= sub {
                u[j + n] = (cur - sub) as u64;
            } else {
                // qhat was one too large: add the divisor back.
                qhat -= 1;
                let mut c = 0u128;
                for i in 0..n {
                    let t = (u[i + j] as u128) + (v[i] as u128) + c;
                    u[i + j] = t as u64;
                    c = t >> 64;
                }
                u[j + n] = ((u[j + n] as u128) + c) as u64;
            }
            q[j] = qhat as u64;
        }

        let r = shr_limbs(&u[..n], shift);
        (BigUint::from_limbs(q), BigUint::from_limbs(r))
    }

    /// `self mod modulus`.
    pub fn rem(&self, modulus: &Self) -> Self {
        self.div_rem(modulus).1
    }

    /// `base^exp mod modulus` (square and multiply).
    pub fn mod_pow(base: &Self, exp: &Self, modulus: &Self) -> Self {
        assert!(!modulus.is_zero(), "BigUint modulus is zero");
        if modulus == &Self::one() {
            return Self::zero();
        }
        let mut result = Self::one();
        let mut b = base.rem(modulus);
        let bits = exp.bits();
        for i in 0..bits {
            if exp.bit(i) {
                result = result.mul(&b).rem(modulus);
            }
            if i + 1 < bits {
                b = b.mul(&b).rem(modulus);
            }
        }
        result
    }
}

impl PartialOrd for BigUint {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for BigUint {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.limbs.len().cmp(&other.limbs.len()) {
            Ordering::Equal => {
                for i in (0..self.limbs.len()).rev() {
                    match self.limbs[i].cmp(&other.limbs[i]) {
                        Ordering::Equal => continue,
                        ord => return ord,
                    }
                }
                Ordering::Equal
            }
            ord => ord,
        }
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn shl_limbs(limbs: &[u64], shift: u32) -> Vec<u64> {
    if shift == 0 {
        return limbs.to_vec();
    }
    let mut out = Vec::with_capacity(limbs.len() + 1);
    let mut carry = 0u64;
    for &l in limbs {
        out.push((l << shift) | carry);
        carry = l >> (64 - shift);
    }
    if carry != 0 {
        out.push(carry);
    }
    out
}

fn shr_limbs(limbs: &[u64], shift: u32) -> Vec<u64> {
    if shift == 0 {
        return limbs.to_vec();
    }
    let n = limbs.len();
    let mut out = vec![0u64; n];
    for i in 0..n {
        let hi = if i + 1 < n { limbs[i + 1] << (64 - shift) } else { 0 };
        out[i] = (limbs[i] >> shift) | hi;
    }
    out
}

fn div_rem_small(limbs: &[u64], d: u64) -> (Vec<u64>, u64) {
    let mut q = vec![0u64; limbs.len()];
    let mut r = 0u128;
    let d = d as u128;
    for i in (0..limbs.len()).rev() {
        let cur = (r << 64) | (limbs[i] as u128);
        q[i] = (cur / d) as u64;
        r = cur % d;
    }
    (q, r as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(s: &str) -> BigUint {
        BigUint::from_hex(s).unwrap()
    }

    /// Hex like Python's `format(n, "x")`: no leading zeros, an odd number of
    /// digits is possible.
    fn hex(n: &BigUint) -> String {
        let bytes = n.to_bytes_be_minimal();
        let mut s = String::new();
        for b in bytes {
            s.push_str(&format!("{:02x}", b));
        }
        if s.len() > 1 && s.starts_with('0') {
            s.remove(0);
        }
        s
    }

    const DH_PRIME: &str = "c71caeb9c6b1c9048e6c522f70f13f73980d40238e3e21c14934d037563d930f48198a0aa7c14058229493d22530f4dbfa336f6e0ac925139543aed44cce7c3720fd51f69458705ac68cd4fe6b6b13abdc9746512969328454f18faf8c595f642477fe96bb2a941d5bcd1d4ac8cc49880708fa9b378e3c4f3a9060bee67cf9a4a4a695811051907e162753b56b0f6b410dba74d8a84b2a14b3144e0ef1284754fd17ed950d5965b4b9dd46582db1178d169c6bc465b0d6ff9ca3928fef5b9ae4e418fc15e83ebea0f87fa9ff5eed70050ded2849f47bf959d956850ce929851f0d8115f635b105ee2e4e15d04b2454bf6f4fadf034b10403119cd8e3b92fcc5b";

    #[test]
    fn bytes_round_trip() {
        let n = h("0102030405060708090a0b0c0d0e0f10");
        assert_eq!(n.to_bytes_be_minimal(), vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(n.to_bytes_be(20), vec![0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(BigUint::from_bytes_be(&n.to_bytes_be(20)), n);
        assert_eq!(BigUint::zero().to_bytes_be_minimal(), vec![0]);
        assert_eq!(BigUint::from_bytes_be(&[]), BigUint::zero());
        assert_eq!(BigUint::from_bytes_be(&[0, 0, 0]), BigUint::zero());
        assert_eq!(BigUint::from_hex("f").unwrap(), BigUint::from_u64(15));
        assert!(BigUint::from_hex("xyz").is_none());
    }

    #[test]
    fn bits_and_bit() {
        assert_eq!(BigUint::zero().bits(), 0);
        assert_eq!(BigUint::from_u64(1).bits(), 1);
        assert_eq!(BigUint::from_u64(255).bits(), 8);
        assert_eq!(BigUint::from_u64(256).bits(), 9);
        let n = h("0102030405060708090a0b0c0d0e0f10");
        assert_eq!(n.bits(), 121);
        assert!(n.bit(120));
        assert!(!n.bit(119));
        assert!(n.bit(0) == false);
        assert!(n.bit(4));
        assert!(!n.bit(1000));
    }

    #[test]
    fn add_sub_cmp() {
        let a = h("ffffffffffffffffffffffffffffffff");
        let b = BigUint::from_u64(1);
        let c = a.add(&b);
        assert_eq!(hex(&c), "100000000000000000000000000000000");
        assert_eq!(c.sub(&a), b);
        assert_eq!(c.checked_sub(&c), Some(BigUint::zero()));
        assert_eq!(a.checked_sub(&c), None);
        assert!(a < c);
        assert!(c > a);
        assert_eq!(a.cmp(&a), Ordering::Equal);
        assert_eq!(BigUint::zero().add(&BigUint::zero()), BigUint::zero());
        // borrow propagation across many limbs
        let big = h("100000000000000000000000000000000000000000000000000000000");
        let d = big.sub(&BigUint::one());
        assert_eq!(hex(&d), "ffffffffffffffffffffffffffffffffffffffffffffffffffffffff");
    }

    #[test]
    fn mul_vector() {
        let a = h("11e56b39bf37f42345b49e9e21ca2da82673f9550ade33892c351bcfcdcd5776b504af871a8008f39e63");
        let b = h("a225dba84fa77e78c7499ef1a539c6fc49d740007905206d5b77986");
        assert_eq!(
            hex(&a.mul(&b)),
            "b55d35e113451a616b4f02a862fb7a0bd5293d514a4a1f823f58b132576e13313daf44d31aff0bdbe602fb267a85ab16e97be2776d026f46004e7e0a474058e8806d26b2d2"
        );
        assert_eq!(a.mul(&BigUint::zero()), BigUint::zero());
        assert_eq!(a.mul(&BigUint::one()), a);
    }

    #[test]
    fn div_rem_vectors() {
        let x = h("59eae8c67b82a70bbf70cfd13fda1b66b5c3e5fb7d83da8a48c199067ac595564b8f2b8a2b712894ae99c2c06d09fc6447f0e37d7b2fe979eee4a50f99731fe947ca1920ab0e3f45aa8431cbb1b9cbca2a7a4949d238bbb");
        let y = h("fcca5fac3433a544d5b6d4b58998ebb56719c7de9fc567371b1db76eb8fb40a07f9b5730ee1");
        let (q, r) = x.div_rem(&y);
        assert_eq!(
            hex(&q),
            "5b0f296da062ac7c6f868abc3a2d93c3fae80e6e702ce2eb8ab15405f6c106b2157a0e94a7142f0a59a4223e623e66a57d3b"
        );
        assert_eq!(
            hex(&r),
            "fa2eba0edbb11f6792ea6b7513711823c6aed1d77c2fbba4f6354989d25222758da605640e0"
        );
        // exact multiple
        let x2 = h("eb2df2e35c8b96323bfc94e28fe8d4167eaeed3433df0464af507a91a85d9d915e1a79105dd87ddf80b4185c9d31d1e01ab93e0cf9ccd79340d9da5f28979");
        let (q2, r2) = x2.div_rem(&y);
        assert_eq!(hex(&q2), "ee2a55d0fec2beeeffef44ec80019a5204e0ed18ca72ac4599");
        assert!(r2.is_zero());
        // dividend smaller than divisor
        let (q3, r3) = y.div_rem(&x);
        assert!(q3.is_zero());
        assert_eq!(r3, y);
        // single limb divisor
        let (q4, r4) = x.div_rem(&BigUint::from_u64(1000003));
        let (q5, r5) = x.div_rem(&BigUint::from_u64(1));
        assert_eq!(q5, x);
        assert!(r5.is_zero());
        assert_eq!(q4.mul(&BigUint::from_u64(1000003)).add(&r4), x);
        assert!(r4 < BigUint::from_u64(1000003));
    }

    #[test]
    fn div_rem_identity_random() {
        // Deterministic xorshift; verifies q*d + r == x and r < d for many sizes.
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..300 {
            let x_len = 1 + (next() % 12) as usize;
            let d_len = 1 + (next() % x_len as u64) as usize;
            let mut xb = Vec::new();
            let mut db = Vec::new();
            for _ in 0..x_len {
                xb.extend_from_slice(&next().to_be_bytes());
            }
            for _ in 0..d_len {
                db.extend_from_slice(&next().to_be_bytes());
            }
            let x = BigUint::from_bytes_be(&xb);
            let d = BigUint::from_bytes_be(&db);
            if d.is_zero() {
                continue;
            }
            let (q, r) = x.div_rem(&d);
            assert!(r < d);
            assert_eq!(q.mul(&d).add(&r), x);
        }
    }

    #[test]
    fn mod_pow_medium() {
        let m = h("925615d91dd203eb132a5b19821b40ee6749bdf1ab9810446b2a5dcae2993a05d5c38b2a9ce1ced56107006a10f19bc0501f837f69bee85131f46e8fde0f7f27");
        let b = h("78bb83ac1cc221b071d7206509a3d29be658d707cf2917bcb652f0bf43d786b7184f412519c25be7f91c3342d45012700abfe4397085de688021d489ea423");
        let e = h("4413bcd34a7b7930eb70d01e057433682fea1e0684ef382d7c85e64df0451e4f857da4fff49f944c3a3216d0a00dc2cac7b2c68bc1193505a5a2eca105aa2");
        assert_eq!(
            hex(&BigUint::mod_pow(&b, &e, &m)),
            "48ec0f06b341a28147409ca267f89bf72379d14e1335b7defea1ad1ea74a8bccbb8bea0df6763699dc6a57af431c36d24c31c70f4f8d2557533e9bf3081a39d4"
        );
    }

    #[test]
    fn mod_pow_dh_prime() {
        let p = h(DH_PRIME);
        assert_eq!(p.bits(), 2048);
        let mut exp_bytes = Vec::new();
        for i in 1..=32u8 {
            exp_bytes.push(i);
        }
        let exp = BigUint::from_bytes_be(&exp_bytes);
        let r = BigUint::mod_pow(&BigUint::from_u64(3), &exp, &p);
        assert_eq!(
            hex(&r),
            "929995bb38b08e85b65a4c47dd9a8756b9d4f1f7bee4877f23a9a9fd3df676144430072731ee3365b0e7084e2da4368572f5da6f26cc323e7e23b197cdb14c6a0988853c9df144bb4c7e60343d4192db781d7e53a38e09ab91973f2c2293ef2a1518eab5f073a5c2fddc55266d15fd5292f1c5a0299b4ea9f075b3d1b9301694164b158182bc055bad7a6ed3e0d6284460a3fef49f28842afbf225b49738a7ceb122216fbcd5355661df1dfe4c924c4cd792160e6a09fdc54d28244b4ddc68bc8d74347fc91bef2877f358772c2621d0e7ec2e07beeccf5f6c78423b4c140f47bb21df0e5667c53eb9d8eb9270fd921abc5ceb9c5a3cc507450ad381f8d73912"
        );
        assert_eq!(r.to_bytes_be(256).len(), 256);
    }

    #[test]
    fn mod_pow_full_2048() {
        let p = h(DH_PRIME);
        let b = h("865b97381424ef98f2f8068d3830ab6e5457f3f26d83a38233c94512f1caee9b790f143c783ea8c5c938600d475df378334cf5f959441da72c8d3f9a794085f1607fa71722a44c6fd8d12f2491df3dbea4726041ac374eed8bca49d9622de24c1cfac13b6d1e96f04a35dec1881f60dcad1885a37130f0c43974497269842a227f8eb3335f062fe2ac84eb6aaa32241c4f7b56bf55724a8aafa2d07c1121a14d8fde5639132a29cf27cd95a026af91d1a71dba495552da89dab4fcb8093f36eb8eca73657965c0fe4d317c68022dd18d3c7ba9e38be9794d3c95ad20819ed6b6e7158a8021f64544e06c85afbaec4ef702ff349d4f876aa39c2b9d9f2ae75e2e");
        let e = h("e6bc482787d249772db7f50b73e55af5a358a9b16ce866baf81facd9e08294c923eb3488ce07c7a216d3ed8a5401357b67ab768eab1105ae3aa783733f7f9b85cdcf804691b95837733e9c95a0f6e6aee6cc2718ed3bcf0cb83bebeb12532f7a8de5676f89fd507029012b1b529f2d888b9b14f111147565ddce84a61c5030961ea7eba7bb565f31caa6a326e39946dbb22d56da893182e86081845aaf468deb2efbdeeb4ecd7a627752718232053676654066a200006ce7c9170557778ea681461a6d0226d31f35740275e8432bfa1ec6365aed472529bd75f9e1e4ccab2da59a7bbd4e61f3ebb35ac31b486deb0cdb44bbd73346c79355b753148bdb0f4e74");
        assert_eq!(
            hex(&BigUint::mod_pow(&b, &e, &p)),
            "bc824fe76800869960a198720ca2372f1684e6c82f1841681ccbed0d318e4945c50593c556d13712316ecf6ce2b13d663d39a9e44699e493bc0895f72cc33d244d910b9f76824a0bcc2668ca5d723047bba6df18a71b7639d12d4dc36978a798722d3a96d259f04936d50ee9bb769ab83465dfe1df2307f736bde701ca08ba0dbcc7b2518a26f2d968fe43780f653e0d61c691942eb33eaf425c79513c325b5f0ae6c89a408d5834c725acca00f3b738be46748674302531e1c630f03c9ed968fca3dd1766bfe76c09412bc0f0bc0e195fe8cba3f9f7f940689e9ffb4c7b6f157410181ed20b658f90d16f95e685fce408f61ef5b96983e135db4aabdf24fa53"
        );
    }

    #[test]
    fn mod_pow_edge_cases() {
        let m = BigUint::from_u64(1_000_000_007);
        assert_eq!(BigUint::mod_pow(&BigUint::from_u64(2), &BigUint::zero(), &m), BigUint::one());
        assert_eq!(BigUint::mod_pow(&BigUint::zero(), &BigUint::from_u64(5), &m), BigUint::zero());
        assert_eq!(BigUint::mod_pow(&BigUint::from_u64(2), &BigUint::from_u64(10), &m), BigUint::from_u64(1024));
        assert_eq!(BigUint::mod_pow(&BigUint::from_u64(7), &BigUint::from_u64(3), &BigUint::one()), BigUint::zero());
    }
}
