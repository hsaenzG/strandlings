# Event passport

Every Strandling has a digital passport. The **owner view** is private. The **public profile** exists only with the owner's explicit consent.

## What it shows

| Field | Owner view | Public profile |
|---|---|---|
| Animated character, current outfit | yes | yes |
| Genesis serial number, personality, species, activation date | yes | yes |
| Achievements, exclusive collectibles | yes | yes |
| Completed quests | yes | yes (partner named only if the partner also consented) |
| Friends met | yes | yes (a non-consenting friend appears as "A fellow Strandling") |
| Friendship timeline | yes | yes (same anonymization) |
| Memories | all | **only the ones the owner selected** |
| Device id, tokens, token hashes | never | never |
| Admin endpoints, audit log | never | never |

## Consent and links

```mermaid
flowchart LR
  Owner["Owner (owner token)"] -->|consent=true| Eng["Engine"]
  Eng --> PID["public_id = 'p' + HMAC-SHA256(secret, agent|rotation)[..20]"]
  PID --> Page["/p/&lt;public_id&gt;"]
  PID --> QR["/api/public/&lt;id&gt;/qr.png | .svg"]
  Owner -->|consent=false| Rot["rotation += 1<br/>old links and QR stop resolving<br/>approved cards cleared"]
```

- The public id is an HMAC of the agent id with a server secret (`data/secret.key`), so it cannot be derived from a serial number or enumerated.
- Revoking consent increments a rotation counter: the old id, page, QR and card URLs return 404. Granting consent again yields a new id.
- Demo reset also rotates the id and clears consent.
- Only the **owner** can consent (not the device, not a presenter): tests `public_profile_needs_consent_...` and `public_passport_requires_consent_...`.

## QR codes

`GET /api/public/<id>/qr.svg` (vector) and `.png` encode `<STRANDLINGS_BASE_URL>/p/<id>` with the `qrcode` crate. Set `STRANDLINGS_BASE_URL` to the public hostname before printing or showing a QR on stage; the default is the local address.

## Pages

- `/p/<id>`: the public passport (`web/passport.html`). It is a static page that fetches the JSON and writes it with `textContent`, so profile text can never inject markup. The server also sends a strict Content-Security-Policy.
- `/owner.html`: the owner app. Token login, wardrobe with live preview, consent toggle, memory selection, card preview and approval.

## Leak tests

The public JSON is scanned in tests for tokens, hashes, the agent id and the word `admin`; the dashboard and owner JSON for token hashes; the public profile is rendered from a type (`PublicProfile`) that has no field for private data, so a leak would need a code change, not a bad input.
