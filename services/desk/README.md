# Front desk of an identity service

A few PHP files on ordinary webspace (PHP 8.1 or newer with `sodium`, no database). People can verify while the computer that checks them is off or stands at home behind a router: the desk hands out signed tickets, takes one sealed packet per ticket and stamps when it came. The identity service fetches the packets, judges them and leaves sealed answers. The desk can read neither. Why and how: [ADR 0056](../../docs/adr/0056-front-desk.md).

## Set up
1. On the identity service's computer: make the two seeds named in `[desk]` of [`issuer.example.toml`](../issuer/issuer.example.toml) (`openssl rand -hex 32`).
2. Copy `index.php`, `desk.php`, `.htaccess` to the webspace, and `config.example.php` as `config.php`. Set `data` to a folder **outside** the web's root.
3. Open `https://<desk>/v1/desk/key`: the desk made its own key. Put it into `[desk] key`.
4. `capita-issuer issuer.toml desk` prints `caller`: put it into `config.php`.
5. Put the two face models (`services/face/fetch-models.sh models`) into the folder `models` names.
6. Start the identity service. `https://<desk>/v1/info` now answers; before, and when the service has not called for `verification.queue_wait`, the desk says it is closed.
7. The app joins with the desk's address as the identity service.

Clocks: both computers need the right time (NTP); more than five minutes apart, calls are refused.

## If the webspace was broken into
Make a new desk: delete the data folder (a new key appears), change `[desk] key`. Nobody's document was readable. Waiting checks are lost; people check again.

## Test
`cargo test -p capita-issuer --test desk` starts this folder with PHP's own web server and sends a whole check through it. Without PHP on the path, name one in `CAPITA_PHP`.
