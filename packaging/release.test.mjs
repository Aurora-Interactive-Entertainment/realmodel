import assert from 'node:assert/strict';
import { test } from 'node:test';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { releaseVersion } from './release.mjs';
import { updateFeed } from './update-feed.mjs';

test('正式版和预发行标签映射到应用版本', () => {
  for (const [tag, version] of [['v2.3.4', '2.3.4'], ['1.0.0-rc.2', '1.0.0-rc.2']]) {
    assert.equal(releaseVersion(tag), version);
  }
});

test('手动试跑使用项目版本，Release 覆盖配置使用标签版本', () => {
  const cli = fileURLToPath(new URL('./release.mjs', import.meta.url));
  const config = JSON.parse(readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url)));
  for (const [args, expected] of [[[], config.version], [['v1.2.3-rc.1'], '1.2.3-rc.1']]) {
    assert.deepEqual(JSON.parse(execFileSync(process.execPath, [cli, ...args])), { version: expected });
  }
});

test('拒绝无法跨平台表示的标签及不安全的文件名', () => {
  for (const tag of ['', 'main', '../1.2.3', 'v01.2.3', '1.2', '65536.0.1', '1.2.3-01', '1.2.3\n', 'v1.2.3;echo']) {
    assert.throws(() => releaseVersion(tag), { name: 'Error' });
  }
});

test('更新清单只映射同一版本及包格式，缺失签名不能发布', () => {
  const feed=updateFeed('v1.2.3','owner/repo',name=>name);
  assert.equal(feed.version,'1.2.3');
  assert.equal(Object.keys(feed.platforms).length,9);
  assert.equal(feed.platforms['darwin-aarch64'],feed.platforms['darwin-x86_64']);
  assert.equal(feed.platforms['linux-aarch64-rpm'].url,'https://github.com/owner/repo/releases/download/v1.2.3/RealModel-1.2.3-linux-arm64.rpm');
  assert.equal(feed.platforms['windows-x86_64'].signature,'RealModel-1.2.3-windows-x64.exe');
  assert.throws(()=>updateFeed('v1.2.3','owner/repo',name=>name.endsWith('.deb')?'':name),/签名/);
});
