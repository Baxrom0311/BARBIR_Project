// Package api embeds the OpenAPI 3.1 spec and the self-hosted Redoc bundle (no external CDN at runtime).
package api

import _ "embed"

//go:embed openapi.yaml
var OpenAPIYAML []byte

//go:embed redoc.standalone.js
var RedocJS []byte

// DocsHTML renders the spec with the vendored Redoc bundle.
const DocsHTML = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>BARIBR API</title>
</head>
<body>
<redoc spec-url="/api/v1/openapi.yaml"></redoc>
<script src="/api/docs/redoc.js"></script>
</body>
</html>`
