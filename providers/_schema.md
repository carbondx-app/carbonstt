# Provider Manifest Schema (`providers/*.toml`)

Drop any `.toml` file into the `providers/` folder right next to `carbonstt.exe` and click **Reload Providers** in Settings.

## Template Variables Available in `url`, `headers`, `query_params`, `on_open`, `flush`, `terminate`
- `{{<field_key>}}` — value of any `[[fields]]` setting (including secrets loaded from OS keyring or portable `secrets.json`)
- `{{endpoint_host}}` — hostname extracted from `endpoint` field (for HTTPS preflight checks)
- `{{languages_json_array}}` — JSON array of selected language codes, e.g. `["lt","en"]`
- `{{languages_csv}}` — comma-separated language codes, e.g. `lt,en`
- `{{vocabulary_json_array}}` — JSON array of active vocabulary terms (truncated to `vocabulary.max_terms`)
- `{{vocabulary_csv}}` — comma-separated active vocabulary terms (truncated to `vocabulary.max_terms`)
- A quoted list, `"key": "{{languages_json_array}}"`, is left out of a JSON frame when empty and sent as a list otherwise. Unquoted, an empty list is sent as `[]`.
- `{{uuid}}` — fresh UUIDv4 per session
- `{{request_id}}` — fresh UUIDv4 per flush request
- `{{audio_b64}}` — base64-encoded PCM chunk (for `audio.transport = "json_base64"`)

## Query parameters
- `omit_if_empty = true` leaves out an empty value or list.
- `repeat = true` sends the parameter once per item; `value` must be a JSON list such as `{{vocabulary_json_array}}`.

## Confirming a flush
- `connection.confirms_flush = true`: after `flush`, wait for a `flush_complete` event.
- `connection.flush_reply_optional = true`: wait only briefly if no text is pending, because the provider may not answer.
- `protocol.incoming.flush_complete_path`: a `final` event with `true` at this path also confirms the flush (Deepgram).

## Incoming Parser Modes (`[protocol.incoming]`)
- `json_events`: matches `event_type_path` against `events.{ready,partial,final,flush_complete,status,error}`. Supports `partial_mode = "replace"` (default) or `"append_delta"` (OpenAI).
- `soniox_tokens`: parses Soniox `tokens[]` arrays separating `is_final = true` and `is_final = false` tokens.
- `gemini_bidi`: parses Gemini `BidiGenerateContent` server frames (`setupComplete`, `serverContent.interimInputTranscription`, `serverContent.inputTranscription`).

## Language support (`[languages]`)
Shown in Settings > Profiles. All keys are optional; without them a language is "Supported" if the language field lists it, otherwise "Unconfirmed".
- `supported`: codes the provider lists. Default: the options of the language field.
- `complete = true`: that list is everything, so other languages are "Not supported".
- `strong`, `limited`: codes with a good published accuracy, or that the provider advises against relying on.
- `[languages.models]`: `model-id = ["en", ...]` for models with their own complete list.
- `note`, `source`, `checked`: shown to the user.

`free_trial` (text) and `signup_url` (`https://`) at the top of the file are shown during first setup, with an optional `highlight` such as "Medical focus". `suggest_order` (a number, lowest first) sorts providers that support a language equally well. With `suggest_for = ["en"]` both count only for those languages.

## Retiring an option
When a provider withdraws a model, remove it from the field's `options` and list it in `retired = ["old-model"]`. A saved setting with that value then uses the field's `default`.
