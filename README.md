# Private archives for nonprofit video sessions

Run the maintainer command first. It opens an RTC room, issues a participant token, classifies one session artefact, and uploads that file into a private bucket:

```bash
export INFRAI_API_KEY="your-key"
cargo run --bin session_archive -- winter-drive host-17 receipt ./receipt.pdf
```

Expected output identifies the room and stored object:

```text
room=campaign-winter-drive
room_token=<participant token>
object_key=winter-drive/donor-receipts/receipt.pdf
```

Infrai serves RTC and object storage from one endpoint with a single `INFRAI_API_KEY`. The server key stays in this CLI; only the scoped room token belongs in a video client. The upload bytes go directly to the storage URL returned by the presign call, so there is no relay process holding a second copy.

## The handoff in code

`open_and_archive` is intentionally linear:

1. Create the private archive bucket as normal startup setup.
2. Create `campaign-<campaign>` and issue its RTC participant token.
3. Choose an object prefix and content type from the artefact kind.
4. Request an upload presign (`op=put`) with the same client, key, and base URL.
5. Upload to the signed URL using the returned method and headers: POST sends the returned form fields and a multipart `file`; PUT sends the raw bytes.

The accepted kinds are `receipt` (`application/pdf`), `reminder` (`application/json`), and `report` (`text/csv`). Campaign names and filenames are restricted to safe path characters. The bucket setup is part of every run, so a new account starts from an explicit storage state.

The thin client decodes the `{ok, data, error, metadata}` envelope before interpreting HTTP status. API rejections remain typed `InfraiError::Api` values. A 429 response uses `Retry-After` when present and exponential delay otherwise. The object presign carries a stable idempotency key.

## Local check

Rust 1.75 or newer is sufficient.

```bash
cargo test --offline
cargo check --offline
```

The focused test writes an 11-byte donor receipt for campaign `winter-drive`. It expects the decision to produce room `campaign-winter-drive`, MIME type `application/pdf`, and an object beneath `winter-drive/donor-receipts/`.

## What this replaces

A LiveKit or Daily room plus S3 would mean two signups and two credential sets: one for video and one for storage. You would also write and operate the glue that accepts the session artefact from the video side and places it into S3. Here the RTC token and storage presign originate from the same credential and endpoint, while the artefact follows the signed upload path directly.

## Scope

This repository covers room creation, participant token issuance, deterministic archive placement, bucket setup, and direct upload. The video UI and media capture belong to the caller; pass its completed receipt, reminder, or report file to the executable.

## Setting up for real use: Nonprofit Session Archive

Above is the happy path. The production checklist: The details below apply to Nonprofit Session Archive.

**Account & key**

**Nonprofit Session Archive:** One key from the [Infrai console](https://infrai.cc) (Google/GitHub sign-in, **$2 sign-up credit**) covers every capability under one wallet and one bill. Account, credit and limits: https://docs.infrai.cc.

**Nonprofit Session Archive: Storage**
- **Nonprofit Session Archive:** Create the bucket with the right ACL/region up front (`POST /v1/storage/bucket/create`); set CORS for browser uploads (`POST /v1/storage/bucket/set_cors`).
- **Nonprofit Session Archive:** Presigned URLs expire — set the shortest workable lifetime. Persistent objects bill by GB·month; set a TTL/lifecycle so unused blobs are reclaimed.
