import { execFileSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  linkSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  renameSync,
  rmSync,
} from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';

const root = fileURLToPath(new URL('../', import.meta.url));
const name = 'VoxBridge Selection Preview';
const identifier = 'com.voxbridge.selection-preview';
const appName = `${name}.app`;
const support = join(homedir(), 'Library', 'Application Support', 'VoxBridge Preview Signing');
const applications = join(homedir(), 'Applications');
const destination = join(applications, appName);
const legacy = join(root, 'native', 'macos', '.build', appName);
const localSigner = join(support, 'tools', 'rcodesign');
const signer = existsSync(localSigner) ? localSigner : 'rcodesign';

function output(command, args) {
  return execFileSync(command, args, { cwd: root, encoding: 'utf8' }).trim();
}

function run(command, args) {
  execFileSync(command, args, { cwd: root, stdio: 'inherit' });
}

function signingIdentity() {
  const identity = join(support, 'preview-signing.pem');
  if (!existsSync(identity)) {
    const temporary = mkdtempSync(join(support, 'identity-'));
    try {
      const generated = join(temporary, 'identity.pem');
      run(signer, [
        'generate-self-signed-certificate',
        '--config-file',
        '/dev/null',
        '--algorithm',
        'ecdsa',
        '--person-name',
        'VoxBridge Local Preview',
        '--pem-unified-file',
        generated,
      ]);
      chmodSync(generated, 0o600);
      try {
        linkSync(generated, identity);
      } catch (error) {
        if (error.code !== 'EEXIST') throw error;
      }
    } finally {
      rmSync(temporary, { recursive: true, force: true });
    }
  }
  const stat = lstatSync(identity);
  if (!stat.isFile() || stat.uid !== process.getuid() || (stat.mode & 0o077) !== 0) {
    throw new Error('本机预览版签名文件必须由当前用户独占。');
  }
  return identity;
}

function applicationId(app) {
  return output('/usr/libexec/PlistBuddy', [
    '-c',
    'Print CFBundleIdentifier',
    join(app, 'Contents', 'Info.plist'),
  ]);
}

function previewProcesses(apps) {
  const executables = new Set(apps.map((app) => join(app, 'Contents', 'MacOS', 'voxbridge')));
  return output('/bin/ps', ['-ax', '-o', 'pid=', '-o', 'comm='])
    .split('\n')
    .map((line) => line.trim().match(/^(\d+)\s+(.+)$/))
    .filter((entry) => entry && executables.has(entry[2]))
    .map((entry) => Number(entry[1]));
}

async function waitFor(check) {
  for (let attempt = 0; attempt < 60; attempt++) {
    if (check()) return true;
    await delay(100);
  }
  return false;
}

async function build() {
  if (process.platform !== 'darwin') throw new Error('预览版打包仅限 macOS。');
  try {
    output(signer, ['--version']);
  } catch {
    throw new Error('找不到 rcodesign。请安装 apple-codesign 后重试。');
  }

  process.umask(0o077);
  mkdirSync(support, { recursive: true, mode: 0o700 });
  const supportStat = lstatSync(support);
  if (
    !supportStat.isDirectory() ||
    supportStat.uid !== process.getuid() ||
    (supportStat.mode & 0o077) !== 0
  ) {
    throw new Error('本机预览版签名目录必须由当前用户独占。');
  }
  mkdirSync(applications, { recursive: true });
  const identity = signingIdentity();
  const fingerprint = output('/usr/bin/openssl', [
    'x509',
    '-in',
    identity,
    '-noout',
    '-fingerprint',
    '-sha1',
  ])
    .split('=')
    .at(-1)
    .replaceAll(':', '')
    .toLowerCase();
  if (!/^[a-f0-9]{40}$/.test(fingerprint)) throw new Error('无法读取预览版签名证书指纹。');
  // This identity stays independent of the build's CDHash and binds the
  // preview bundle ID to a private signing key unique to this developer.
  const requirement = `identifier "${identifier}" and certificate leaf = H"${fingerprint}"`;

  const config = JSON.stringify({ productName: name, identifier });
  const metadata = JSON.parse(
    output('cargo', [
      'metadata',
      '--format-version',
      '1',
      '--no-deps',
      '--locked',
      '--manifest-path',
      'src-tauri/Cargo.toml',
    ]),
  );
  run(join(root, 'node_modules', '.bin', 'tauri'), [
    'build',
    '--debug',
    '--bundles',
    'app',
    '--no-sign',
    '--config',
    config,
  ]);

  const stage = mkdtempSync(join(applications, '.voxbridge-preview-'));
  const candidate = join(stage, appName);
  const backup = join(stage, 'previous-preview');
  let keepBackup = false;
  try {
    run('/usr/bin/ditto', [
      join(metadata.target_directory, 'debug', 'bundle', 'macos', appName),
      candidate,
    ]);
    if (applicationId(candidate) !== identifier) throw new Error('预览版应用标识不匹配。');
    const requirementFile = join(stage, 'preview.csreq');
    run('/usr/bin/csreq', ['-r', `=${requirement}`, '-b', requirementFile]);
    run(signer, [
      'sign',
      '--config-file',
      '/dev/null',
      '--timestamp-url',
      'none',
      '--pem-file',
      identity,
      '--code-requirements-file',
      requirementFile,
      '--entitlements-xml-file',
      join(root, 'src-tauri', 'Entitlements.plist'),
      candidate,
    ]);
    run('/usr/bin/codesign', ['--verify', '--deep', '--strict', candidate]);
    run('/usr/bin/codesign', ['--verify', '--strict', '-R', `=${requirement}`, candidate]);

    const replacing = existsSync(destination);
    if (replacing && applicationId(destination) !== identifier) {
      throw new Error('安装位置已有其他应用，已保留该应用。');
    }
    const legacyRunning = previewProcesses([legacy]).length > 0;
    for (const pid of previewProcesses([destination, legacy])) {
      try {
        process.kill(pid, 'SIGTERM');
      } catch (error) {
        if (error.code !== 'ESRCH') throw error;
      }
    }
    if (!(await waitFor(() => previewProcesses([destination, legacy]).length === 0))) {
      throw new Error('旧预览版仍在运行，请退出后重试。');
    }

    if (replacing) renameSync(destination, backup);
    try {
      renameSync(candidate, destination);
      run('/usr/bin/open', ['-g', '-n', destination]);
      if (!(await waitFor(() => previewProcesses([destination]).length > 0))) {
        throw new Error('更新后的预览版未启动。');
      }
    } catch (error) {
      keepBackup = replacing;
      if (existsSync(destination)) renameSync(destination, candidate);
      if (replacing) {
        renameSync(backup, destination);
        keepBackup = false;
        run('/usr/bin/open', ['-g', '-n', destination]);
      } else if (legacyRunning) {
        run('/usr/bin/open', ['-g', '-n', legacy]);
      }
      throw error;
    }
    console.log(`本机预览版已安装并启动。\n${destination}`);
  } finally {
    if (!keepBackup) rmSync(stage, { recursive: true, force: true });
  }
}

build().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
