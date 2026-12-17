//! Logowanie SASL (RFC 6120) z wyborem mechanizmu: SCRAM z wiązaniem kanału (`-PLUS`, RFC 5802,
//! wiązanie `tls-exporter` z RFC 9266 – tylko TLS 1.3), gdy serwer je ogłasza i przyjmuje ten typ
//! wiązania (XEP-0440), potem SCRAM bez wiązania, na końcu PLAIN.
//!
//! Zastępuje `client_login` z `tokio-xmpp` 6, który przy dostępnym wiązaniu kanału próbował tylko
//! mechanizmów `-PLUS` i PLAIN – serwer z samym SCRAM-SHA-1 (bez `-PLUS`) dostawał hasło przez
//! PLAIN. Mechanizmy SCRAM i PLAIN – ze skrzynki `sasl` (ta sama co w `tokio-xmpp`); tu tylko
//! kolejność i wymiana elementów.

use std::collections::BTreeSet;
use std::io;
use std::str::FromStr;

use futures::{SinkExt, StreamExt};
use sasl::client::Mechanism;
use sasl::client::mechanisms::{Plain, Scram};
use sasl::common::scram::{Sha1, Sha256};
use sasl::common::{ChannelBinding, Credentials};
use tokio::io::{AsyncBufRead, AsyncWrite};
use tokio_xmpp::error::{AuthError, Error as XError, ProtocolError};
use tokio_xmpp::parsers::sasl::{Auth, Mechanism as XMechanism, Nonza, Response};
use tokio_xmpp::parsers::sasl_cb::{SaslChannelBinding, Type as CbType};
use tokio_xmpp::xmlstream::{InitiatingStream, ReadError, XmppStream, XmppStreamElement};

type Boxed = Box<dyn Mechanism + Send + Sync>;

/// Mechanizm do użycia: nazwa (jak w ogłoszeniu serwera) i sposób wiązania kanału.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub name: &'static str,
    /// Wiązanie kanału dla nagłówka GS2: `p=…` (PLUS), `y` (program umie, serwer nie ogłasza
    /// `-PLUS`), `n` (bez wiązania).
    pub binding: Binding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binding {
    Plus,
    Unsupported,
    None,
}

/// Wybór mechanizmu według ogłoszenia serwera. `have_exporter` – połączenie daje wiązanie
/// `tls-exporter` (TLS 1.3); `cb_types` – typy wiązań ogłoszone przez serwer (XEP-0440), `None` –
/// serwer ich nie ogłasza (wtedy `tls-exporter` zakładamy, jak przewiduje XEP-0440 §4).
pub(crate) fn choose(
    offered: &BTreeSet<String>,
    have_exporter: bool,
    cb_types: Option<&SaslChannelBinding>,
) -> Option<Choice> {
    let exporter_ok =
        have_exporter && cb_types.is_none_or(|t| t.types.contains(&CbType::TlsExporter));
    let any_plus = offered.iter().any(|m| m.ends_with("-PLUS"));
    if exporter_ok {
        for name in ["SCRAM-SHA-256-PLUS", "SCRAM-SHA-1-PLUS"] {
            if offered.contains(name) {
                return Some(Choice {
                    name,
                    binding: Binding::Plus,
                });
            }
        }
    }
    // Bez `-PLUS`: „y” mówi serwerowi, że program umie wiązać, ale serwer nie ogłosił `-PLUS`
    // (wykrycie usunięcia `-PLUS` przez pośrednika). Ogłoszony `-PLUS` z innym typem wiązania – „n”.
    let binding = if have_exporter && !any_plus {
        Binding::Unsupported
    } else {
        Binding::None
    };
    for name in ["SCRAM-SHA-256", "SCRAM-SHA-1"] {
        if offered.contains(name) {
            return Some(Choice { name, binding });
        }
    }
    offered.contains("PLAIN").then_some(Choice {
        name: "PLAIN",
        binding: Binding::None,
    })
}

fn mechanism(choice: &Choice, creds: Credentials, cb: ChannelBinding) -> Result<Boxed, XError> {
    let creds = creds.with_channel_binding(match choice.binding {
        Binding::Plus => cb,
        Binding::Unsupported => ChannelBinding::Unsupported,
        Binding::None => ChannelBinding::None,
    });
    let m: Boxed = match choice.name {
        "SCRAM-SHA-256-PLUS" | "SCRAM-SHA-256" => {
            Box::new(Scram::<Sha256>::from_credentials(creds).map_err(AuthError::Sasl)?)
        }
        "SCRAM-SHA-1-PLUS" | "SCRAM-SHA-1" => {
            Box::new(Scram::<Sha1>::from_credentials(creds).map_err(AuthError::Sasl)?)
        }
        _ => Box::new(Plain::from_credentials(creds).map_err(AuthError::Sasl)?),
    };
    Ok(m)
}

/// Logowanie na strumieniu po otrzymaniu cech; sukces kończy się (jak w RFC 6120) restartem
/// strumienia. `cb` – wiązanie kanału z połączenia TLS.
pub(crate) async fn authenticate<S: AsyncBufRead + AsyncWrite + Unpin>(
    mut stream: XmppStream<S>,
    offered: &BTreeSet<String>,
    cb_types: Option<&SaslChannelBinding>,
    creds: Credentials,
    cb: ChannelBinding,
) -> Result<InitiatingStream<S>, XError> {
    let have_exporter = matches!(cb, ChannelBinding::TlsExporter(_));
    let choice = choose(offered, have_exporter, cb_types).ok_or(AuthError::NoMechanism)?;
    let mut mech = mechanism(&choice, creds, cb)?;
    let name = XMechanism::from_str(mech.name()).map_err(ProtocolError::Parsers)?;
    stream
        .send(&XmppStreamElement::Sasl(Nonza::Auth(Auth {
            mechanism: name,
            data: mech.initial(),
        })))
        .await?;
    loop {
        match stream
            .next()
            .await
            .map(|v| v.and_then(|v| v.into_read_error()))
        {
            Some(Ok(XmppStreamElement::Sasl(Nonza::Challenge(c)))) => {
                let data = mech.response(&c.data).map_err(AuthError::Sasl)?;
                stream
                    .send(&XmppStreamElement::Sasl(Nonza::Response(Response { data })))
                    .await?;
            }
            Some(Ok(XmppStreamElement::Sasl(Nonza::Success(s)))) => {
                // SCRAM: podpis serwera w danych sukcesu – serwer zna hasło (RFC 5802 §5.1 v=).
                if !s.data.is_empty() {
                    mech.success(&s.data).map_err(AuthError::Sasl)?;
                }
                return Ok(stream.initiate_reset());
            }
            Some(Ok(XmppStreamElement::Sasl(Nonza::Failure(f)))) => {
                return Err(AuthError::Fail(f.defined_condition).into());
            }
            Some(Ok(XmppStreamElement::Sasl(_))) => {}
            Some(Ok(el)) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("nieoczekiwany element w czasie logowania: {el:?}"),
                )
                .into());
            }
            Some(Err(ReadError::HardError(e))) => return Err(e.into()),
            Some(Err(ReadError::ParseError(e))) => {
                return Err(io::Error::new(io::ErrorKind::InvalidData, e).into());
            }
            Some(Err(ReadError::SoftTimeout)) => {}
            Some(Err(ReadError::StreamFooterReceived)) | None => return Err(XError::Disconnected),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn cb(types: &[CbType]) -> SaslChannelBinding {
        SaslChannelBinding {
            types: types.to_vec(),
        }
    }

    #[test]
    fn plus_when_offered_and_type_matches() {
        // jix.im (ejabberd, 2026-12-16): SCRAM-SHA-1-PLUS, tls-exporter i tls-server-end-point.
        let offered = set(&["PLAIN", "SCRAM-SHA-1-PLUS", "SCRAM-SHA-1", "X-OAUTH2"]);
        let types = cb(&[CbType::TlsExporter, CbType::TlsServerEndPoint]);
        let c = choose(&offered, true, Some(&types)).unwrap();
        assert_eq!((c.name, c.binding), ("SCRAM-SHA-1-PLUS", Binding::Plus));
        // TLS 1.2 – bez wiązania, ale nadal SCRAM, nie PLAIN.
        let c = choose(&offered, false, Some(&types)).unwrap();
        assert_eq!((c.name, c.binding), ("SCRAM-SHA-1", Binding::None));
    }

    #[test]
    fn scram_not_plain_when_server_has_no_plus() {
        let offered = set(&["PLAIN", "SCRAM-SHA-1", "SCRAM-SHA-256"]);
        let c = choose(&offered, true, None).unwrap();
        assert_eq!((c.name, c.binding), ("SCRAM-SHA-256", Binding::Unsupported));
    }

    #[test]
    fn other_binding_type_falls_back_without_y_flag() {
        let offered = set(&["SCRAM-SHA-256-PLUS", "SCRAM-SHA-256"]);
        let types = cb(&[CbType::TlsServerEndPoint]);
        let c = choose(&offered, true, Some(&types)).unwrap();
        assert_eq!((c.name, c.binding), ("SCRAM-SHA-256", Binding::None));
    }

    #[test]
    fn plain_only_and_nothing_known() {
        // jabster.pl (2026-12-16): tylko PLAIN.
        let c = choose(&set(&["PLAIN"]), true, None).unwrap();
        assert_eq!((c.name, c.binding), ("PLAIN", Binding::None));
        assert!(choose(&set(&["X-OAUTH2", "EXTERNAL"]), true, None).is_none());
    }
}
