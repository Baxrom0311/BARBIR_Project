# Stage 1: Build static ultra-fast Go binary
FROM golang:1.22-alpine AS builder
WORKDIR /src

RUN apk add --no-cache ca-certificates tzdata
COPY go.mod go.sum ./
RUN go mod download

COPY . .
ARG VERSION=1.0.0-dev
RUN CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build \
    -trimpath -ldflags="-s -w -X github.com/Vafoyev/baribr-backend/internal/version.Version=${VERSION}" \
    -o /out/baribiz-server ./cmd/server

# Stage 2: Minimal distroless/scratch production image (~12 MB)
FROM scratch
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=builder /usr/share/zoneinfo /usr/share/zoneinfo
COPY --from=builder /out/baribiz-server /baribiz-server

ENV PORT=8080
ENV TZ=Asia/Tashkent
EXPOSE 8080

ENTRYPOINT ["/baribiz-server"]
