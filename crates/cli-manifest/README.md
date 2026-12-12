# firemage-cli-manifest

Implements the offline manifest commands and the remote apply command. Apply validates aliases and confirms every referenced secret before uploading file-backed assets and kernels. A direct apply uses the same upload routines. Export reads an existing data directory and leaves secret values out of the manifest.
