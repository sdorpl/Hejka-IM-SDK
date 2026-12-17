//! Logowanie SCRAM-SHA-1 i SCRAM-SHA-256 serwera testowego (RFC 5802; serwerowa część skrzynki
//! `sasl`) – klient sprawdza wybór mechanizmu i podpis serwera. Bez wiązania kanału (serwer bez TLS).

use std::collections::HashMap;

use sasl::common::scram::{Sha1, Sha256};
use sasl::common::{ChannelBinding, Identity};
use sasl::secret::{Pbkdf2Sha1, Pbkdf2Sha256};
use sasl::server::mechanisms::Scram;
use sasl::server::{Mechanism, Provider, ProviderError, Response};

/// Iteracje PBKDF2 (testy – mało, żeby były szybkie).
const ITERATIONS: u32 = 4096;
const SALT: &[u8] = b"hejka-testserver";

/// Hasła użytkowników (kopia z chwili logowania).
#[derive(Clone)]
pub(super) struct Users(pub HashMap<String, String>);

impl Users {
    fn password(&self, identity: &Identity) -> Result<&str, ProviderError> {
        match identity {
            Identity::Username(u) => self
                .0
                .get(u)
                .map(String::as_str)
                .ok_or(ProviderError::AuthenticationFailed),
            Identity::None => Err(ProviderError::AuthenticationFailed),
        }
    }
}

impl Provider<Pbkdf2Sha1> for Users {
    fn provide(&self, identity: &Identity) -> Result<Pbkdf2Sha1, ProviderError> {
        Pbkdf2Sha1::derive(self.password(identity)?, SALT, ITERATIONS)
            .map_err(ProviderError::DeriveError)
    }
}
sasl::impl_validator_using_provider!(Users, Pbkdf2Sha1);

impl Provider<Pbkdf2Sha256> for Users {
    fn provide(&self, identity: &Identity) -> Result<Pbkdf2Sha256, ProviderError> {
        Pbkdf2Sha256::derive(self.password(identity)?, SALT, ITERATIONS)
            .map_err(ProviderError::DeriveError)
    }
}
sasl::impl_validator_using_provider!(Users, Pbkdf2Sha256);

/// Mechanizm serwera dla nazwy z `<auth>`; nieznana – `None`. `sasl` 0.5 po stronie serwera bez
/// wiązania kanału odrzuca nagłówek GS2 `n,,` (żąda `y`) – serwer „umie” więc wiązanie z pustymi
/// danymi: `n,,` przechodzi, a podpis liczony jest z samego nagłówka, jak u klienta.
pub(super) fn mechanism(name: &str, users: Users) -> Option<Box<dyn Mechanism + Send>> {
    let cb = ChannelBinding::TlsUnique(Vec::new());
    match name {
        "SCRAM-SHA-1" => Some(Box::new(Scram::<Sha1, _>::new(users, cb))),
        "SCRAM-SHA-256" => Some(Box::new(Scram::<Sha256, _>::new(users, cb))),
        _ => None,
    }
}

/// Wynik kroku: zalogowany (nazwa i dane sukcesu) albo kolejne wyzwanie.
pub(super) type Step = Result<(String, Vec<u8>), Vec<u8>>;

/// Krok wymiany: `Ok(Ok(nazwa))` – zalogowany (z danymi sukcesu), `Ok(Err(dane))` – wyzwanie.
pub(super) fn step(m: &mut (dyn Mechanism + Send), data: &[u8]) -> Result<Step, ()> {
    match m.respond(data) {
        Ok(Response::Success(Identity::Username(u), extra)) => Ok(Ok((u, extra))),
        Ok(Response::Proceed(challenge)) => Ok(Err(challenge)),
        _ => Err(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sasl::client::Mechanism as _;

    #[test]
    fn client_and_server_agree() {
        let users = Users([("jan".to_owned(), "tajne".to_owned())].into());
        for (name, pw, ok) in [
            ("SCRAM-SHA-256", "tajne", true),
            ("SCRAM-SHA-1", "zle", false),
        ] {
            let mut srv = mechanism(name, users.clone()).unwrap();
            let creds = sasl::common::Credentials::default()
                .with_username("jan")
                .with_password(pw)
                .with_channel_binding(ChannelBinding::None);
            let mut cli: Box<dyn sasl::client::Mechanism> = if name.ends_with("256") {
                Box::new(
                    sasl::client::mechanisms::Scram::<Sha256>::from_credentials(creds).unwrap(),
                )
            } else {
                Box::new(sasl::client::mechanisms::Scram::<Sha1>::from_credentials(creds).unwrap())
            };
            let Ok(Err(challenge)) = step(srv.as_mut(), &cli.initial()) else {
                panic!("brak wyzwania")
            };
            let resp = cli.response(&challenge).unwrap();
            match step(srv.as_mut(), &resp) {
                Ok(Ok((user, signature))) => {
                    assert!(ok);
                    assert_eq!(user, "jan");
                    cli.success(&signature).unwrap();
                }
                _ => assert!(!ok),
            }
        }
    }
}
