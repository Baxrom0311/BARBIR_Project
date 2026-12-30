// Kassa installer manifest (written by scripts/build_installer.ps1, deployed next to /yuklab-olish).
export interface InstallerManifest {
  version: string
  file: string
  sha256: string
  size: number
}

// Strict parse: a missing manifest may be answered with the site's HTML fallback, which must not show as a checksum.
export function parseInstallerManifest(text: string): InstallerManifest | null {
  let raw: unknown
  try { raw = JSON.parse(text) } catch { return null }
  if (!raw || typeof raw !== 'object') return null
  const m = raw as Record<string, unknown>
  const sha = typeof m.sha256 === 'string' ? m.sha256.trim().toLowerCase() : ''
  const version = typeof m.version === 'string' ? m.version.trim() : ''
  if (!/^[0-9a-f]{64}$/.test(sha) || !/^\d+\.\d+\.\d+([-.+][0-9A-Za-z.-]+)?$/.test(version)) return null
  const size = typeof m.size === 'number' && Number.isFinite(m.size) && m.size > 0 ? Math.round(m.size) : 0
  const file = typeof m.file === 'string' && m.file ? m.file : 'BariBiz-Setup.exe'
  return { version, file, sha256: sha, size }
}

// "12,4 MB" (Uzbek decimal comma).
export function sizeLabel(bytes: number): string {
  if (!(bytes > 0)) return ''
  const mb = bytes / (1024 * 1024)
  return `${mb.toFixed(1).replace('.', ',')} MB`
}
