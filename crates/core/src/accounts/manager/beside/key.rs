//! What signs in at a server of calendars or contacts, bound to both of its ends: the server it was given for, and for the
//! mail's password the mail server it belongs to. Nothing outside this file can make it fit another one, so no way through the
//! states of [`super`] can show a password to a server it wasn't meant for.

use my_mail_dav::Service;
use my_mail_model::MailServer;
use my_mail_net::Host;
use secrecy::SecretString;

/// A password with the one server that may see it.
#[derive(Clone)]
pub(super) struct Key {
    whose: Whose,
    to: To,
}

#[derive(Clone)]
enum Whose {
    /// The one of the mail at this server.
    Mails(Box<MailServer>),
    /// One of its own.
    Own(SecretString),
}

#[derive(Clone)]
enum To {
    /// The server the address or what was typed leads to. The first name that is settled is the one, and stays it.
    First,
    Server(Host, u16),
    /// None: the address of the service has no host.
    Nobody,
}

/// What a server may be shown.
pub(super) enum Shown<'a> {
    /// The mail's password, whatever it is by now.
    Mails,
    Own(&'a SecretString),
}

impl To {
    fn of(service: &Service) -> Self {
        super::place(service).map_or(Self::Nobody, |(host, port)| Self::Server(host, port))
    }
}

impl Key {
    /// The password of the mail at `mail`, for the server that is found.
    pub(super) fn mails(mail: &MailServer) -> Self {
        Self {
            whose: Whose::Mails(Box::new(mail.clone())),
            to: To::First,
        }
    }

    /// A password that was typed together with the address of its server.
    pub(super) const fn typed(password: SecretString) -> Self {
        Self {
            whose: Whose::Own(password),
            to: To::First,
        }
    }

    /// A password that was typed for this server.
    pub(super) fn for_server(service: &Service, password: SecretString) -> Self {
        Self {
            whose: Whose::Own(password),
            to: To::of(service),
        }
    }

    /// The server is known now. It doesn't change any more.
    pub(super) fn settle(&mut self, service: &Service) {
        if matches!(self.to, To::First) {
            self.to = To::of(service);
        }
    }

    /// What `service` may be shown, while the mail is at `mail`. `None` when this was meant for another one.
    pub(super) fn show(&self, service: &Service, mail: &MailServer) -> Option<Shown<'_>> {
        let (To::Server(host, port), Some((at, at_port))) = (&self.to, super::place(service))
        else {
            return None;
        };
        if (host, *port) != (&at, at_port) {
            return None;
        }
        match &self.whose {
            Whose::Own(password) => Some(Shown::Own(password)),
            Whose::Mails(of) => (**of == *mail).then_some(Shown::Mails),
        }
    }

    /// A password of its own, written the way its provider does.
    pub(super) fn written(self, how: impl FnOnce(SecretString) -> SecretString) -> Self {
        let whose = match self.whose {
            Whose::Own(password) => Whose::Own(how(password)),
            mails @ Whose::Mails(_) => mails,
        };
        Self { whose, ..self }
    }

    pub(super) const fn is_own(&self) -> bool {
        matches!(self.whose, Whose::Own(_))
    }
}

#[cfg(test)]
mod tests {
    use my_mail_dav::Kind;
    use std::num::NonZeroU16;

    use my_mail_model::Encryption;

    use super::*;

    fn service(address: &str) -> Service {
        Service::of_account(Kind::Calendars, address, false, Vec::new()).unwrap()
    }

    #[test]
    fn a_password_is_for_the_first_server_and_for_no_other() {
        let mail = mail("mail.example.net");
        let (one, two) = (
            service("https://dav.example.org/"),
            service("https://dav.example.com/"),
        );
        let port = service("https://dav.example.org:8443/");
        let mut typed = Key::typed("secret".into());
        assert!(typed.show(&one, &mail).is_none(), "no server is settled");
        typed.settle(&one);
        typed.settle(&two);
        for (key, is_own) in [
            (typed, true),
            (Key::for_server(&one, "secret".into()), true),
            (
                {
                    let mut mails = Key::mails(&mail);
                    mails.settle(&one);
                    mails
                },
                false,
            ),
        ] {
            assert_eq!(key.is_own(), is_own);
            let key = key.written(|_| "written".into());
            assert!(key.show(&one, &mail).is_some());
            assert!(key.show(&two, &mail).is_none());
            assert!(key.show(&port, &mail).is_none());
        }
    }

    #[test]
    fn the_mails_password_is_that_of_the_server_the_mail_had() {
        let at = service("https://dav.example.org/");
        let (old, new) = (mail("mail.example.net"), mail("mail.example.com"));
        let mut key = Key::mails(&old);
        key.settle(&at);
        assert!(matches!(key.show(&at, &old), Some(Shown::Mails)));
        assert!(key.show(&at, &new).is_none());
        // One of its own has nothing to do with the mail.
        assert!(
            Key::for_server(&at, "secret".into())
                .show(&at, &new)
                .is_some()
        );
    }

    fn mail(host: &str) -> MailServer {
        MailServer::new(
            host,
            NonZeroU16::new(993).unwrap(),
            Encryption::Tls,
            "ann@example.org",
        )
        .unwrap()
    }
}
