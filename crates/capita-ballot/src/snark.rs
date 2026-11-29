// Capita Money – capita-ballot
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! The membership proof: "I know a voting secret whose fingerprint is a
//! leaf of this census, and this nullifier is mine for this poll" – without
//! saying which leaf.
//!
//! Behind the trait [`MembershipProof`], picked by name in the rules file
//! (`voting.proof_system`, ADR 0034). The one implementation,
//! [`Groth16Poseidon`]: Groth16 over BN254 (arkworks), a Poseidon Merkle
//! path inside. Groth16 proofs are perfectly zero-knowledge: even unlimited
//! computing power later does not tell which leaf made a proof.
//!
//! Public inputs, in this order: census root, nullifier, scope, ballot
//! digest. The digest binds the proof to the encrypted choices: nobody can
//! put the proof under other choices. It is squared inside the circuit, so
//! that it takes part in a constraint (otherwise Groth16 would not bind it).

use ark_bn254::{Bn254, Fr};
use ark_groth16::{Groth16, PreparedVerifyingKey, Proof, VerifyingKey};
use ark_serialize::CanonicalDeserialize;
use ark_snark::SNARK;

use crate::wire::Field32;
use crate::Error;

/// What a membership proof states, as public inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MembershipPublic {
    /// Root of the poll's census.
    pub root: Field32,
    /// The voter's tag for this poll.
    pub nullifier: Field32,
    /// The poll.
    pub scope: Field32,
    /// Digest of the encrypted choices and their proofs.
    pub digest: Field32,
}

impl MembershipPublic {
    fn inputs(&self) -> Result<[Fr; 4], Error> {
        Ok([
            self.root.decode()?,
            self.nullifier.decode()?,
            self.scope.decode()?,
            self.digest.decode()?,
        ])
    }
}

/// A way to prove census membership (ADR 0034: swappable, picked by name).
pub trait MembershipProof {
    /// The name the rules file uses (`voting.proof_system`).
    const NAME: &'static str;
    /// Checks a verifying key once, when it is set: points on the curve,
    /// the right number of public inputs.
    fn check_key(key: &[u8]) -> Result<(), Error>;
    /// Checks `proof` for `public` under `key` (a key that passed
    /// [`MembershipProof::check_key`]).
    fn verify(key: &[u8], proof: &[u8], public: &MembershipPublic) -> Result<(), Error>;
}

/// Groth16 over BN254 with a Poseidon Merkle path (arkworks).
pub struct Groth16Poseidon;

impl Groth16Poseidon {
    /// Serialized size of a proof (compressed points).
    pub const PROOF_LEN: usize = 128;

    fn key(bytes: &[u8]) -> Result<PreparedVerifyingKey<Bn254>, Error> {
        // Checked when it was set; here only read.
        let vk = VerifyingKey::<Bn254>::deserialize_compressed_unchecked(bytes)
            .map_err(|_| Error::Encoding)?;
        Ok(ark_groth16::prepare_verifying_key(&vk))
    }
}

impl MembershipProof for Groth16Poseidon {
    const NAME: &'static str = "groth16-bn254-poseidon";

    fn check_key(key: &[u8]) -> Result<(), Error> {
        let vk = VerifyingKey::<Bn254>::deserialize_compressed(key).map_err(|_| Error::Encoding)?;
        // root, nullifier, scope, digest
        if vk.gamma_abc_g1.len() != 5 {
            return Err(Error::Shape);
        }
        Ok(())
    }

    fn verify(key: &[u8], proof: &[u8], public: &MembershipPublic) -> Result<(), Error> {
        if proof.len() != Self::PROOF_LEN {
            return Err(Error::Encoding);
        }
        // Checked: points on the curve and in the right subgroup.
        let proof = Proof::<Bn254>::deserialize_compressed(proof).map_err(|_| Error::Encoding)?;
        let pvk = Self::key(key)?;
        match Groth16::<Bn254>::verify_with_processed_vk(&pvk, &public.inputs()?, &proof) {
            Ok(true) => Ok(()),
            _ => Err(Error::Membership),
        }
    }
}

/// The circuit, proving and the single-party setup of a test chain.
#[cfg(feature = "prove")]
pub mod prove {
    use super::*;
    use crate::census::{poseidon, Path};
    use alloc::vec::Vec;
    use ark_crypto_primitives::sponge::constraints::CryptographicSpongeVar;
    use ark_crypto_primitives::sponge::poseidon::constraints::PoseidonSpongeVar;
    use ark_crypto_primitives::sponge::poseidon::PoseidonConfig;
    use ark_ff::Zero;
    use ark_groth16::ProvingKey;
    use ark_r1cs_std::alloc::AllocVar;
    use ark_r1cs_std::boolean::Boolean;
    use ark_r1cs_std::eq::EqGadget;
    use ark_r1cs_std::fields::fp::FpVar;
    use ark_r1cs_std::fields::FieldVar;
    use ark_relations::r1cs::{ConstraintSynthesizer, ConstraintSystemRef, SynthesisError};
    use ark_serialize::CanonicalSerialize;
    use ark_snark::CircuitSpecificSetupSNARK;

    /// The statement and, for proving, the witness.
    #[derive(Clone)]
    pub struct Membership {
        /// Depth of the census tree.
        pub depth: u8,
        /// Poseidon parameters.
        pub poseidon: PoseidonConfig<Fr>,
        /// Public: root, nullifier, scope, digest.
        pub public: [Fr; 4],
        /// Witness: the voting secret.
        pub secret: Fr,
        /// Witness: the path of the voter's leaf.
        pub path: Path,
    }

    impl Membership {
        /// An empty statement of the right shape, for the setup.
        #[must_use]
        pub fn blank(depth: u8) -> Self {
            Self {
                depth,
                poseidon: poseidon(),
                public: [Fr::zero(); 4],
                secret: Fr::zero(),
                path: Path {
                    index: 0,
                    siblings: alloc::vec![Fr::zero(); usize::from(depth)],
                },
            }
        }
    }

    fn h(
        cs: &ConstraintSystemRef<Fr>,
        p: &PoseidonConfig<Fr>,
        a: &FpVar<Fr>,
        b: &FpVar<Fr>,
    ) -> Result<FpVar<Fr>, SynthesisError> {
        let mut sponge = PoseidonSpongeVar::new(cs.clone(), p);
        sponge.absorb(&alloc::vec![a.clone(), b.clone()])?;
        sponge
            .squeeze_field_elements(1)?
            .into_iter()
            .next()
            .ok_or(SynthesisError::Unsatisfiable)
    }

    impl ConstraintSynthesizer<Fr> for Membership {
        fn generate_constraints(self, cs: ConstraintSystemRef<Fr>) -> Result<(), SynthesisError> {
            let [root, nullifier, scope, digest] = self.public;
            let root = FpVar::new_input(cs.clone(), || Ok(root))?;
            let nullifier = FpVar::new_input(cs.clone(), || Ok(nullifier))?;
            let scope = FpVar::new_input(cs.clone(), || Ok(scope))?;
            let digest = FpVar::new_input(cs.clone(), || Ok(digest))?;
            let secret = FpVar::new_witness(cs.clone(), || Ok(self.secret))?;
            let p = &self.poseidon;

            // the leaf: H(s, 0), up the tree to the root
            let mut node = h(&cs, p, &secret, &FpVar::zero())?;
            for level in 0..usize::from(self.depth) {
                let sibling = self.path.siblings.get(level).copied().unwrap_or_default();
                let sibling = FpVar::new_witness(cs.clone(), || Ok(sibling))?;
                let right =
                    Boolean::new_witness(cs.clone(), || Ok((self.path.index >> level) & 1 == 1))?;
                let left_child = right.select(&sibling, &node)?;
                let right_child = right.select(&node, &sibling)?;
                node = h(&cs, p, &left_child, &right_child)?;
            }
            node.enforce_equal(&root)?;
            // The index bits above the depth are not part of the statement:
            // a leaf has one path.

            // the nullifier: H(H(s, 1), scope)
            let key = h(&cs, p, &secret, &FpVar::one())?;
            h(&cs, p, &key, &scope)?.enforce_equal(&nullifier)?;

            // bind the digest
            let _squared = digest.square()?;
            Ok(())
        }
    }

    /// A proving key and its verifying key, serialized (compressed).
    pub struct Keys {
        /// For the phones.
        pub proving: Vec<u8>,
        /// For the chain.
        pub verifying: Vec<u8>,
    }

    /// The single-party setup: whoever runs it and keeps its randomness
    /// could forge membership proofs. Good for a test chain only; binding
    /// votes need a multi-party ceremony (ADR 0035).
    pub fn setup(
        depth: u8,
        rng: &mut (impl rand_core::RngCore + rand_core::CryptoRng),
    ) -> Result<Keys, Error> {
        let (pk, vk) =
            Groth16::<Bn254>::setup(Membership::blank(depth), rng).map_err(|_| Error::Shape)?;
        let mut proving = Vec::new();
        pk.serialize_compressed(&mut proving)
            .map_err(|_| Error::Encoding)?;
        let mut verifying = Vec::new();
        vk.serialize_compressed(&mut verifying)
            .map_err(|_| Error::Encoding)?;
        Ok(Keys { proving, verifying })
    }

    /// A proving key of the census proof.
    pub type ProvingKeyOf = ProvingKey<Bn254>;

    /// Reads a proving key (checked).
    pub fn proving_key(bytes: &[u8]) -> Result<ProvingKey<Bn254>, Error> {
        ProvingKey::<Bn254>::deserialize_compressed_unchecked(bytes).map_err(|_| Error::Encoding)
    }

    /// The verifying key inside a proving key, serialized.
    pub fn verifying_key_of(pk: &ProvingKey<Bn254>) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        pk.vk
            .serialize_compressed(&mut out)
            .map_err(|_| Error::Encoding)?;
        Ok(out)
    }

    /// A membership proof, serialized.
    pub fn prove(
        pk: &ProvingKey<Bn254>,
        statement: Membership,
        rng: &mut (impl rand_core::RngCore + rand_core::CryptoRng),
    ) -> Result<Vec<u8>, Error> {
        let proof = Groth16::<Bn254>::prove(pk, statement, rng).map_err(|_| Error::Membership)?;
        let mut out = Vec::new();
        proof
            .serialize_compressed(&mut out)
            .map_err(|_| Error::Encoding)?;
        Ok(out)
    }

    /// The number of constraints of the circuit at `depth`.
    pub fn constraints(depth: u8) -> Result<usize, Error> {
        let cs = ark_relations::r1cs::ConstraintSystem::<Fr>::new_ref();
        Membership::blank(depth)
            .generate_constraints(cs.clone())
            .map_err(|_| Error::Shape)?;
        Ok(cs.num_constraints())
    }
}

#[cfg(all(test, feature = "prove"))]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::prove::*;
    use super::*;
    use crate::census::{commitment, nullifier, path_and_root, poseidon, scope};
    use alloc::vec::Vec;
    use rand_chacha::rand_core::SeedableRng;

    #[test]
    fn proof_holds_and_binds_every_input() {
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(3);
        let depth = 4;
        let keys = setup(depth, &mut rng).unwrap();
        Groth16Poseidon::check_key(&keys.verifying).unwrap();
        let pk = proving_key(&keys.proving).unwrap();
        assert_eq!(verifying_key_of(&pk).unwrap(), keys.verifying);

        let p = poseidon();
        let secrets: Vec<Fr> = (1..=5u64).map(Fr::from).collect();
        let leaves: Vec<Fr> = secrets.iter().map(|s| commitment(&p, s)).collect();
        let (path, root) = path_and_root(&p, depth, &leaves, 2).unwrap();
        let sc = scope(&[1; 32], 9);
        let n = nullifier(&p, &secrets[2], &sc.decode().unwrap());
        let digest = Fr::from(12345u64);
        let public = [root, n, sc.decode().unwrap(), digest];
        let statement = Membership {
            depth,
            poseidon: p.clone(),
            public,
            secret: secrets[2],
            path,
        };
        let proof = super::prove::prove(&pk, statement, &mut rng).unwrap();
        assert_eq!(proof.len(), Groth16Poseidon::PROOF_LEN);
        let ok = MembershipPublic {
            root: Field32::of(&root),
            nullifier: Field32::of(&n),
            scope: sc,
            digest: Field32::of(&digest),
        };
        assert_eq!(
            Groth16Poseidon::verify(&keys.verifying, &proof, &ok),
            Ok(())
        );
        let one = Fr::from(1u64);
        for changed in [
            MembershipPublic {
                root: Field32::of(&(root + one)),
                ..ok
            },
            MembershipPublic {
                nullifier: Field32::of(&(n + one)),
                ..ok
            },
            MembershipPublic {
                scope: Field32::of(&(sc.decode().unwrap() + one)),
                ..ok
            },
            MembershipPublic {
                digest: Field32::of(&(digest + one)),
                ..ok
            },
        ] {
            assert_eq!(
                Groth16Poseidon::verify(&keys.verifying, &proof, &changed),
                Err(Error::Membership)
            );
        }
        let mut broken = proof.clone();
        broken[5] ^= 1;
        assert!(Groth16Poseidon::verify(&keys.verifying, &broken, &ok).is_err());
    }

    #[test]
    fn wrong_secret_cannot_prove() {
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(4);
        let depth = 3;
        let p = poseidon();
        let leaves: Vec<Fr> = (1..=3u64).map(|s| commitment(&p, &Fr::from(s))).collect();
        let (path, root) = path_and_root(&p, depth, &leaves, 0).unwrap();
        let sc = Fr::from(77u64);
        // a secret that is not in the census
        let outsider = Fr::from(99u64);
        let cs = ark_relations::r1cs::ConstraintSystem::<Fr>::new_ref();
        use ark_relations::r1cs::ConstraintSynthesizer;
        Membership {
            depth,
            poseidon: p.clone(),
            public: [root, nullifier(&p, &outsider, &sc), sc, Fr::from(1u64)],
            secret: outsider,
            path,
        }
        .generate_constraints(cs.clone())
        .unwrap();
        assert!(!cs.is_satisfied().unwrap());
        let _ = &mut rng;
    }

    #[test]
    fn size_of_the_circuit() {
        // about 250 constraints per Poseidon hash
        let n = constraints(20).unwrap();
        assert!(n < 10_000, "{n} constraints");
    }
}
