# AppArmor

`my-mail` gives my-mail one right: to make the user namespace that the mail viewer's sandbox needs. Without
it Ubuntu 24.04 and later refuse, and my-mail then shows no formatted messages; the sandbox is never turned
off.

The `.deb` carries the profile in `/opt/my-mail/share/apparmor/` and its `postinst` puts it into
`/etc/apparmor.d/` where the system can read it. AppArmor 3 (Debian 12) cannot: it knows neither `abi/4.0`
nor `userns`, and a profile it cannot read makes its service fail at every start. It does not restrict user
namespaces either, so nothing is lost there. Changes of one's own go to `/etc/apparmor.d/local/my-mail`.
