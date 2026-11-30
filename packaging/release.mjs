import { readFileSync } from 'node:fs';

export function releaseVersion(tag) {
  const parts = /^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/.exec(tag);
  // Windows 文件版本的每一段最多 16 位。预发行标识遵循 SemVer。
  if (!parts || parts[0] !== tag || parts.slice(1, 4).some(n => Number(n) > 65535)
      || parts[4]?.split('.').some(part => /^0\d+$/.test(part))) {
    throw new Error('Release 标签请使用 v1.2.3、1.2.3 或 v1.2.3-rc.1 格式。');
  }
  return tag.replace(/^v/, '');
}

if (import.meta.main) {
  const config = JSON.parse(readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url)));
  console.log(JSON.stringify({ version: releaseVersion(process.argv[2] || config.version) }));
}
