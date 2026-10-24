Explicit credential-provider definitions shared by native clients and WebAssembly.

- Stored AWS providers reference existing scalar secrets; instance profiles reference host-authorized metadata profiles.
- Metadata URLs accept literal EC2 metadata addresses. Host configuration must explicitly allow loopback emulators.
- Definitions contain references only, never resolved credentials.
