import {readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {releaseVersion} from './release.mjs';

export function updateFeed(tag, repo, signatureFor) {
  const version = releaseVersion(tag);
  const platforms = {};
  // 每个 Linux 客户端只接受自身包格式；macOS 两种架构使用同一通用应用包。
  function entry(suffix) {
    const name = `RealModel-${version}-${suffix}`;
    const signature = signatureFor(name).trim();
    if (!signature) throw new Error(`缺少更新签名：${name}`);
    return {url:`https://github.com/${repo}/releases/download/${tag}/${name}`, signature};
  }
  platforms['windows-x86_64'] = entry('windows-x64.exe');
  platforms['darwin-aarch64'] = platforms['darwin-x86_64'] = entry('macos-universal.app.tar.gz');
  for (const [arch,label] of [['x86_64','x64'],['aarch64','arm64']]) {
    for (const ext of ['AppImage','deb','rpm']) {
      platforms[`linux-${arch}-${ext.toLowerCase()}`] = entry(`linux-${label}.${ext}`);
    }
  }
  return {version, platforms};
}

if (import.meta.main) {
  const [tag, repo, dir] = process.argv.slice(2);
  const feed = updateFeed(tag, repo, name => readFileSync(join(dir, name + '.sig'), 'utf8'));
  writeFileSync(join(dir,'latest.json'),JSON.stringify(feed,null,2)+'\n');
}
