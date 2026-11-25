# Requirements: Digital passport, QR profile and share cards

Consent-gated public profile, QR, 1080 cards with owner preview and approval.

EARS notation. Each requirement has measurable acceptance criteria and a traceable test.

| ID | Requirement | Acceptance criteria | Verified by |
|---|---|---|---|
| PAS-1 | The system shall create a public profile only after the owner gives explicit consent, and only the owner shall be able to give it. | Without consent: 404; presenter/device consent attempts rejected. | public_profile_needs_consent_... |
| PAS-2 | The public profile shall never include device credentials, the agent id, private memories, personal data or administrative endpoints. | JSON scanned for tokens, hashes, agent id, `admin`. | public_profile_needs_consent_...; public_passport_requires_consent_... |
| PAS-3 | Where the owner selects memories, the profile shall show only those; where a friend has not consented, the profile shall not name that friend. | Friend shown as "A fellow Strandling"; timeline rewritten. | public_profile_needs_consent_... |
| PAS-4 | When the owner revokes consent, the system shall invalidate the public id, QR and card URLs. | 404 on all; new id after re-consent. | public_passport_requires_consent_... |
| PAS-5 | The system shall provide a QR code (SVG and PNG) linking to the public profile. | Valid PNG; SVG starts with `<svg`. | qr_codes_encode_the_public_link |
| PAS-6 | The system shall generate collectible cards at 1080x1080 and 1080x1920 as PNG, with artwork, equipped items, name, personality, serial, achievements, edition and branding. | PNG headers and dimensions; bytes deterministic; changes when the outfit changes. | share_cards_are_png_at_the_required_sizes; card_changes_when_the_outfit_changes |
| PAS-7 | The system shall let the owner preview a card and shall publish only a card whose bytes the owner approved; the system shall never post to social media. | Approval bound to SHA-256; stale approval 409; `published_automatically=false`. | public_passport_requires_consent_and_cards_require_approval_of_the_exact_preview |
