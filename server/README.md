# Friends server

A small Cloudflare Worker with a D1 database and one Durable Object, made to
stay within Cloudflare's free plan. Don't add a payment card to the account: at
the daily limit friends stop until the next day, and nothing is billed.

## Try it on this PC

    npm install
    npx wrangler d1 migrations apply DB --local
    npx wrangler dev
    npm test

A debug build of the app uses it with
`HYDRA_FRIENDS_SERVER=http://127.0.0.1:8787`.

## Put it online

    npx wrangler login
    npx wrangler d1 create chez-haruo-friends

Copy the number it prints to `database_id` in `wrangler.jsonc`, then:

    npx wrangler d1 migrations apply DB --remote
    npx wrangler deploy

The address it prints goes in `FRIENDS_SERVER` in
`crates/hydra-brand/src/lib.rs`.

## Remove a bad picture

Replace `NAME` with the person's name:

    npx wrangler d1 execute DB --remote --command "DELETE FROM pictures WHERE user = (SELECT id FROM users WHERE name = 'NAME'); UPDATE users SET picture = 'letter:0' WHERE name = 'NAME'"
