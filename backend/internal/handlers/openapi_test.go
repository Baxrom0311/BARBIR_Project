package handlers

import (
	"net/http"
	"net/http/httptest"
	"sort"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/api"
	"gopkg.in/yaml.v3"
)

// Routes deliberately not documented in the spec: the docs endpoints themselves.
func undocumented(path string) bool {
	return path == "/api/v1/openapi.yaml" || path == "/api/docs" || strings.HasPrefix(path, "/api/docs/")
}

func TestOpenAPIMatchesRoutes(t *testing.T) {
	a := &API{}
	routed := map[string]bool{}
	a.registerRoutes(func(pattern string, _ func(http.ResponseWriter, *http.Request)) {
		method, path, ok := strings.Cut(pattern, " ")
		if !ok {
			t.Fatalf("pattern without method: %q", pattern)
		}
		if path == "/{$}" {
			path = "/"
		}
		if undocumented(path) {
			return
		}
		routed[strings.ToLower(method)+" "+path] = true
	})

	var spec struct {
		OpenAPI string                          `yaml:"openapi"`
		Paths   map[string]map[string]yaml.Node `yaml:"paths"`
	}
	if err := yaml.Unmarshal(api.OpenAPIYAML, &spec); err != nil {
		t.Fatalf("parse openapi.yaml: %v", err)
	}
	if !strings.HasPrefix(spec.OpenAPI, "3.1") {
		t.Errorf("openapi version = %q", spec.OpenAPI)
	}
	documented := map[string]bool{}
	for path, ops := range spec.Paths {
		for method := range ops {
			switch method {
			case "get", "post", "put", "delete", "patch":
				documented[method+" "+path] = true
			}
		}
	}
	var problems []string
	for k := range routed {
		if !documented[k] {
			problems = append(problems, "route missing from spec: "+k)
		}
	}
	for k := range documented {
		if !routed[k] {
			problems = append(problems, "spec lists unrouted operation: "+k)
		}
	}
	sort.Strings(problems)
	if len(problems) > 0 {
		t.Fatal(strings.Join(problems, "\n"))
	}
}

func TestDocsEndpoints(t *testing.T) {
	h := (&API{}).Routes()
	for path, ctype := range map[string]string{
		"/api/v1/openapi.yaml": "application/yaml",
		"/api/docs":            "text/html",
		"/api/docs/redoc.js":   "text/javascript",
	} {
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, httptest.NewRequest("GET", path, nil))
		if rec.Code != 200 || !strings.HasPrefix(rec.Header().Get("Content-Type"), ctype) || rec.Body.Len() == 0 {
			t.Errorf("%s: code=%d ctype=%q len=%d", path, rec.Code, rec.Header().Get("Content-Type"), rec.Body.Len())
		}
	}
}
