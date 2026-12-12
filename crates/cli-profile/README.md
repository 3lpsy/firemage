# firemage-cli-profile

Resolves command-line and environment overrides against a saved Firemage client profile. Login, refresh, logout and API key storage use the selected profile and refuse to overwrite credentials if its identity changed during the request. The crate also owns interactive OIDC login and client proxy policy for those requests.
