// Shared protected publication for explicitly reviewed saved-provider edits.
// Every caller must construct a scope-checked postimage before publication.
use super::*;
use crate::protection::{open_ordinary_record, SecretProtector, SecretPurpose};
use musebench_core::finance::ordinary_amount::OrdinaryCurrency;
use serde_json::{json, value::RawValue, Value};
use zeroize::Zeroizing;
use FinancePublicationError::{Rejected, Stale, Unknown};

impl OrdinaryFinanceOwner {
    /// Returns a zeroized copy of the exact admitted plaintext at the reviewed
    /// ciphertext fence. No provider secrets are returned to the desktop UI.
    pub(super) fn read_admitted(
        &mut self,
        basis: &super::provider_reader::Basis,
    ) -> Result<(Zeroizing<Vec<u8>>, [u8; 32]), FinancePublicationError> {
        if basis.read_only || !SecretProtector::windows().available(SecretPurpose::Finance) {
            return Err(Rejected);
        }
        let mut ciphertext = self.current_ciphertext()?.ok_or(Stale)?;
        let digest: [u8; 32] = Sha256::digest(&*ciphertext).into();
        if digest != basis.cipher {
            return Err(Stale);
        }
        let plain =
            open_ordinary_record(&mut ciphertext, SecretPurpose::Finance).map_err(|_| Rejected)?;
        super::saved_provider::project(plain).map_err(|_| Rejected)?;
        self.revalidate().map_err(|_| Rejected)?;
        Ok((Zeroizing::new(plain.to_vec()), digest))
    }

    /// Publish a caller-validated postimage using the existing atomic protected
    /// publisher. Confirmation checks both the complete exact bytes and provider
    /// admission before replacing the old read fence.
    pub(super) fn publish_provider_edit(
        &mut self,
        basis: &mut super::provider_reader::Basis,
        expected_cipher: [u8; 32],
        plain: Zeroizing<Vec<u8>>,
        next_rev: i64,
    ) -> Result<(), FinancePublicationError> {
        if expected_cipher != basis.cipher {
            return Err(Stale);
        }
        let (before, current) = self.read_admitted(basis)?;
        if current != expected_cipher {
            return Err(Stale);
        }
        let old = super::saved_provider::project(&before).map_err(|_| Rejected)?;
        let next = super::saved_provider::project(&plain).map_err(|_| Rejected)?;
        if old.revision().checked_add(1) != Some(next_rev) || next.revision() != next_rev {
            return Err(Stale);
        }
        let expected_plain: [u8; 32] = Sha256::digest(&*plain).into();
        let (_, expected_hash) = self.publish_edit(Some(expected_cipher), |_| Ok((plain, ())))?;
        let new_basis =
            self.confirm_provider_postimage(&expected_hash, expected_plain, next_rev)?;
        *basis = new_basis;
        Ok(())
    }

    pub(super) fn confirm_provider_postimage(
        &mut self,
        expected_hash: &str,
        expected_plain: [u8; 32],
        next_rev: i64,
    ) -> Result<super::provider_reader::Basis, FinancePublicationError> {
        let confirmed = (|| {
            let mut cipher = self.current_ciphertext().ok()??;
            let cipher_hash: [u8; 32] = Sha256::digest(&*cipher).into();
            if format!("{:x}", Sha256::digest(&*cipher)) != expected_hash {
                return None;
            }
            let reopened = open_ordinary_record(&mut cipher, SecretPurpose::Finance).ok()?;
            if <[u8; 32]>::from(Sha256::digest(&*reopened)) != expected_plain {
                return None;
            }
            let saved = super::saved_provider::project(reopened).ok()?;
            if saved.revision() != next_rev {
                return None;
            }
            let raw: &RawValue = serde_json::from_slice(reopened).ok()?;
            let mut hash = Sha256::new();
            super::cold::semantic_value(raw, &mut hash, 0).ok()?;
            let semantic = hash.finalize().into();
            self.revalidate().ok()?;
            Some(super::provider_reader::Basis {
                cipher: cipher_hash,
                semantic,
                read_only: false,
            })
        })();
        confirmed.ok_or_else(|| {
            self.fence_unknown();
            Unknown
        })
    }

    pub(super) fn provider_budget_remove(
        &mut self, basis: &mut super::provider_reader::Basis, params: &Value,
    ) -> Result<Value, FinancePublicationError> {
        let (before,cipher) = self.read_admitted(basis)?;
        let postimage = super::budget::remove_postimage(&before,params,true)?;
        let revision = params["revision"].as_i64().and_then(|n|n.checked_add(1)).ok_or(Rejected)?;
        self.publish_provider_edit(basis,cipher,postimage,revision)?;
        Ok(json!({"revision":revision,"month":params["month"],"currency":params["currency"],"category":params["category"],"amountMinor":null}))
    }

    pub(super) fn provider_budget_set(
        &mut self,
        basis: &mut super::provider_reader::Basis,
        params: &Value,
        digits: u8,
    ) -> Result<Value, FinancePublicationError> {
        let code = params["currency"].as_str().ok_or(Rejected)?;
        let currency = OrdinaryCurrency::for_code(code).ok_or(Rejected)?;
        if currency.digits != digits {
            return Err(Rejected);
        }
        let amount = super::budget::checked_amount(params, digits)?;
        let formatted = currency.format(amount, false, false).ok_or(Rejected)?;
        let (before, cipher) = self.read_admitted(basis)?;
        let next = super::budget::postimage(&before, params, amount, true)?;
        let next_revision = params["revision"]
            .as_i64()
            .and_then(|n| n.checked_add(1))
            .ok_or(Rejected)?;
        self.publish_provider_edit(basis, cipher, next, next_revision)?;
        Ok(
            json!({"revision":next_revision,"month":params["month"],"currency":code,"category":params["category"],"amountMinor":amount,"formattedAmount":formatted}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_budget_postimage_preserves_every_unrelated_raw_byte() {
        let original = br#"{"version":1,"revision":5,"config":{"clientId":"synthetic-client","secret":"synthetic-secret","environment":"sandbox","opaque":"\ud800"},"link":{"token":"synthetic-token","url":"synthetic-url","expiresAt":"synthetic-expiry","itemId":null,"done":[],"exchanging":false},"items":[],"accounts":[],"transactions":[],"budgets":{"USD:Food":100,"EUR:Other":3},"opaque":{"cursor":"synthetic-cursor","value":1.2000,"\udfff":"\ud800"}}"#;
        let params = json!({"operation":"budgetSet","revision":5,"month":"2026-11","currency":"USD","category":"Food","amount":"2.50","expectedMinor":100});
        let amount = super::super::budget::checked_amount(&params, 2).unwrap();
        let actual = super::super::budget::postimage(original, &params, amount, true).unwrap();
        let expected = std::str::from_utf8(original)
            .unwrap()
            .replace("\"revision\":5", "\"revision\":6")
            .replace("\"USD:Food\":100", "\"USD:Food\":250");
        assert_eq!(&*actual, expected.as_bytes());
        let mut stale = params.clone();
        stale["expectedMinor"] = json!(99);
        assert!(super::super::budget::postimage(original, &stale, amount, true).is_err());
        let mut invalid = original.to_vec();
        let pos = invalid.windows(8).position(|v| v == b"sandbox\"").unwrap();
        invalid[pos] = b'x';
        assert!(super::super::budget::postimage(&invalid, &params, amount, true).is_err());
    }
}
