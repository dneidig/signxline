import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  cpSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { checkConfigs, checkFolder, mergeConfigs } from "./check-config.mjs";
import { makeSigner } from "./lib/test-signer.mjs";

const RELEASE = fileURLToPath(new URL(".", import.meta.url));
const FOLDER = new URL("../src-tauri/", import.meta.url);

function readConfig(name) {
  return JSON.parse(readFileSync(new URL(name, FOLDER), "utf8"));
}

// The real release configuration with this key.
function releaseWithKey(key) {
  const config = readConfig("tauri.release.conf.json");
  config.plugins.updater.pubkey = key;
  return config;
}

const BASE = readConfig("tauri.conf.json");
const KEY = makeSigner().newKey("test");
const GOOD = [BASE, releaseWithKey(KEY)];

const EMPTY_KEY = "the public key is empty; the maintainer fills it in";

test("real_configuration_with_a_key_follows_the_rules", () => {
  assert.deepEqual(checkConfigs(GOOD), []);
});

test("empty_key_is_refused", () => {
  assert.deepEqual(checkConfigs([BASE, releaseWithKey("")]), [EMPTY_KEY]);
});

test("later_file_may_change_the_rest", () => {
  const later = {
    $schema: "other",
    bundle: {
      targets: ["deb"],
      createUpdaterArtifacts: false,
      resources: { "../THIRD-PARTY.txt": "THIRD-PARTY.txt" },
      windows: { nsis: { installMode: "currentUser" } },
    },
  };
  assert.deepEqual(checkConfigs([BASE, later, releaseWithKey(KEY)]), []);
  assert.deepEqual(checkConfigs([...GOOD, later]), []);
  // The same value again is no change.
  assert.deepEqual(checkConfigs([...GOOD, { identifier: BASE.identifier }]), []);
});

test("config_rules", () => {
  const updater = (change) => ({ plugins: { updater: change } });
  const windows = (change) => ({ bundle: { windows: change } });
  const endpoints = `plugins.updater.endpoints is not only ${
    releaseWithKey(KEY).plugins.updater.endpoints[0]
  }`;
  const signed = "plugins.updater.requireSignedVersion is not true";
  const passive = 'plugins.updater.windows is not only the installMode "passive"';
  const signCommand = "bundle.windows.signCommand is not the call of release/sign-windows.ps1";
  const artifacts = "bundle.createUpdaterArtifacts is not off";
  const version = "there is a version, but the one in Cargo.toml counts";
  const notBase = (key) => `"${key}" is not what tauri.conf.json says`;

  // A later file with one change, and the one rule that it breaks.
  for (const [later, rule] of [
    [{ plugins: { shell: {} } }, 'plugins must not have "shell"'],
    [JSON.parse('{"plugins":{"__proto__":{}}}'), 'plugins must not have "__proto__"'],
    [{ plugins: [] }, 'plugins has no "updater"'],
    [updater(5), "plugins.updater is not an object"],

    ...[
      "dangerousInsecureTransportProtocol",
      "dangerous-insecure-transport-protocol",
      "dangerousAcceptInvalidCerts",
      "allowDowngrades",
      "allow-downgrades",
      "require-signed-version",
    ].map((key) => [updater({ [key]: false }), `plugins.updater must not have "${key}"`]),

    [updater({ endpoints: [] }), endpoints],
    [updater({ endpoints: ["https://example.com/latest.json"] }), endpoints],
    [updater({ endpoints: [...GOOD[1].plugins.updater.endpoints, "https://a.b"] }), endpoints],
    [updater({ endpoints: GOOD[1].plugins.updater.endpoints[0] }), endpoints],

    [updater({ requireSignedVersion: false }), signed],
    [updater({ requireSignedVersion: "true" }), signed],

    [updater({ windows: { installMode: "quiet" } }), passive],
    [updater({ windows: { installerArgs: ["/x"] } }), passive],
    [updater({ windows: "passive" }), passive],

    [updater({ pubkey: "" }), EMPTY_KEY],
    [
      updater({ pubkey: " " }),
      "plugins.updater.pubkey: not a public key: it is not plain base64",
    ],
    [
      updater({ pubkey: `${KEY}\n` }),
      "plugins.updater.pubkey: not a public key: it is not plain base64",
    ],
    [updater({ pubkey: 5 }), "plugins.updater.pubkey: not a public key: it is not plain base64"],

    [{ bundle: "x" }, signCommand],
    [windows({ signCommand: "signtool %1" }), signCommand],
    [windows({ signCommand: { args: ["%1"] } }), signCommand],
    [windows({ signCommand: { other: 1 } }), signCommand],

    [{ bundle: { createUpdaterArtifacts: true } }, artifacts],
    [{ bundle: { createUpdaterArtifacts: "v1Compatible" } }, artifacts],

    [{ version: "0.1.0" }, version],

    [{ identifier: "com.example.other" }, notBase("identifier")],
    [{ productName: "other" }, notBase("productName")],
    [{ app: { security: { csp: "default-src *" } } }, notBase("app")],
    [{ app: { withGlobalTauri: true } }, notBase("app")],
    [{ build: { beforeBuildCommand: "x" } }, notBase("build")],
    [{ mainBinaryName: "other" }, notBase("mainBinaryName")],
  ]) {
    assert.deepEqual(checkConfigs([...GOOD, later]), [rule], JSON.stringify(later));
  }

  // A release file without one of its keys.
  for (const [remove, rule] of [
    [(config) => delete config.plugins, 'plugins has no "updater"'],
    [(config) => delete config.plugins.updater, 'plugins has no "updater"'],
    ...["pubkey", "endpoints", "requireSignedVersion", "windows"].map((key) => [
      (config) => delete config.plugins.updater[key],
      `plugins.updater has no "${key}"`,
    ]),
    [(config) => delete config.bundle, signCommand],
    [(config) => delete config.bundle.windows, signCommand],
    [(config) => delete config.bundle.windows.signCommand, signCommand],
  ]) {
    const config = releaseWithKey(KEY);
    remove(config);
    assert.deepEqual(checkConfigs([BASE, config]), [rule], String(remove));
  }

  // In the base itself.
  assert.deepEqual(checkConfigs([{ ...BASE, version: "0.1.0" }, GOOD[1]]), [version]);
  const inBase =
    '"plugins" is in tauri.conf.json, but only the release file sets up the updater';
  for (const plugins of [{}, { updater: {} }, GOOD[1].plugins, null]) {
    assert.deepEqual(checkConfigs([{ ...BASE, plugins }, GOOD[1]]), [inBase]);
  }
  assert.deepEqual(checkConfigs([{ ...BASE, plugins: { shell: {} } }, GOOD[1]]), [
    inBase,
    'plugins must not have "shell"',
  ]);

  // All broken rules are there, not only the first.
  const two = { version: "0.1.0", plugins: { updater: { pubkey: "" } } };
  assert.deepEqual(checkConfigs([...GOOD, two]), [EMPTY_KEY, version]);
});

test("null_in_a_later_file_is_refused", () => {
  const isNull = (path) => `${path} is null, which a later file must not have`;
  for (const [later, path] of [
    [{ $schema: null }, "$schema"],
    [{ other: null }, "other"],
    [{ bundle: { resources: null } }, "bundle.resources"],
    [{ bundle: { windows: { nsis: null } } }, "bundle.windows.nsis"],
    [{ bundle: { targets: ["deb", null] } }, "bundle.targets[1]"],
    [{ bundle: { targets: [["deb"], [{ a: null }]] } }, "bundle.targets[1][0].a"],
  ]) {
    assert.deepEqual(checkConfigs([...GOOD, later]), [isNull(path)]);
    assert.deepEqual(checkConfigs([BASE, later, GOOD[1]]), [isNull(path)]);
  }

  // Each of them is named, beside what else it breaks.
  const later = { identifier: null, plugins: { updater: { requireSignedVersion: null } } };
  assert.deepEqual(checkConfigs([...GOOD, later]), [
    isNull("identifier"),
    isNull("plugins.updater.requireSignedVersion"),
    'plugins.updater has no "requireSignedVersion"',
    '"identifier" is not what tauri.conf.json says',
  ]);

  // The base is read as it is.
  const base = { ...BASE, bundle: { ...BASE.bundle, copyright: null } };
  assert.deepEqual(checkConfigs([base, GOOD[1]]), []);
});

test("config_that_is_not_an_object_is_refused", () => {
  const rule = "not every configuration is an object";
  for (const configs of [[], [null], [BASE, null], [BASE, []], ["x", GOOD[1]], [BASE, undefined]]) {
    assert.deepEqual(checkConfigs(configs), [rule]);
  }
  // Nothing is in there, and it isn't a crash.
  assert.deepEqual(checkConfigs([{}]), [
    'plugins has no "updater"',
    "bundle.windows.signCommand is not the call of release/sign-windows.ps1",
  ]);
});

test("merge_is_that_of_rfc_7396", () => {
  for (const [target, patch, expected] of [
    [{ a: "b" }, { a: "c" }, { a: "c" }],
    [{ a: "b" }, { b: "c" }, { a: "b", b: "c" }],
    [{ a: "b", b: "c" }, { a: null }, { b: "c" }],
    [{ a: "b" }, { c: null }, { a: "b" }],
    // Arrays are replaced.
    [{ a: ["b", "c"] }, { a: ["d"] }, { a: ["d"] }],
    [{ a: [1] }, { a: [null] }, { a: [null] }],
    [{ a: { b: 1, c: 2 } }, { a: { b: 3, c: null } }, { a: { b: 3 } }],
    // An object over something else.
    [{ a: "b" }, { a: { c: 1 } }, { a: { c: 1 } }],
    [{ a: ["b"] }, { a: { c: 1, d: null } }, { a: { c: 1 } }],
    [{}, { a: { b: { c: null } } }, { a: { b: {} } }],
    // A null that was there stays.
    [{ a: null }, { b: 1 }, { a: null, b: 1 }],
    [{ a: 1 }, ["c"], ["c"]],
  ]) {
    assert.deepEqual(mergeConfigs([target, patch]), expected);
  }
  assert.deepEqual(mergeConfigs([{ a: 1 }]), { a: 1 });
  assert.deepEqual(mergeConfigs([{ a: 1 }, { a: 2, b: 2 }, { a: 3 }]), { a: 3, b: 2 });

  const merged = mergeConfigs([{}, JSON.parse('{"__proto__":{"a":1}}')]);
  assert.deepEqual(Object.keys(merged), ["__proto__"]);
  assert.equal(merged.a, undefined);
});

test("files_that_tauri_adds_by_itself_are_refused", () => {
  const names = [
    "tauri.linux.conf.json",
    "tauri.macos.conf.json",
    "tauri.windows.conf.json",
    "tauri.linux.conf.json5",
    "tauri.macos.conf.json5",
    "tauri.windows.conf.json5",
    "tauri.conf.json5",
    "Tauri.toml",
    "Tauri.linux.toml",
    "Tauri.macos.toml",
    "Tauri.windows.toml",
    "tauri.toml",
    "TAURI.Windows.Conf.json",
  ];
  for (const name of names) {
    assert.deepEqual(checkFolder(["Cargo.toml", name]), [
      `${name} must not be there, because Tauri reads it by itself`,
    ]);
  }
  assert.equal(checkFolder(names).length, names.length);

  const real = readdirSync(FOLDER);
  assert.ok(real.includes("tauri.conf.json"));
  assert.deepEqual(checkFolder(real), []);
});

// A copy of the script with a folder of its own, because it takes no arguments.
test("command_sets_the_exit_code", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "check-config-"));
  t.after(() => rmSync(dir, { recursive: true }));
  const script = join(dir, "release", "check-config.mjs");
  mkdirSync(join(dir, "release"));
  cpSync(join(RELEASE, "check-config.mjs"), script);
  cpSync(join(RELEASE, "lib"), join(dir, "release", "lib"), { recursive: true });
  mkdirSync(join(dir, "src-tauri"));
  const write = (name, text) => writeFileSync(join(dir, "src-tauri", name), text);
  const run = (...args) => spawnSync(process.execPath, [script, ...args], { encoding: "utf8" });
  const assertBroken = (...starts) => {
    const result = run();
    const lines = result.stderr.trimEnd().split("\n");
    assert.equal(lines.length, starts.length, result.stderr);
    for (const [index, start] of starts.entries()) {
      assert.ok(lines[index].startsWith(`configuration: ${start}`), result.stderr);
    }
    assert.equal(result.stdout, "");
    assert.equal(result.status, 1);
  };

  write("tauri.conf.json", JSON.stringify(BASE));
  write("tauri.release.conf.json", JSON.stringify(GOOD[1]));
  assertBroken("tauri.package.conf.json: ENOENT");

  write("tauri.package.conf.json", "{}");
  const good = run();
  assert.equal(good.stderr, "");
  assert.equal(good.stdout, "release configuration ok\n");
  assert.equal(good.status, 0);

  // Each of the three files is read.
  write("tauri.package.conf.json", '{ "version": "0.1.0" }');
  write("tauri.release.conf.json", JSON.stringify(releaseWithKey("")));
  write("tauri.linux.conf.json", "{}");
  assertBroken("tauri.linux.conf.json must not be there", EMPTY_KEY, "there is a version");

  write("tauri.package.conf.json", "{");
  assertBroken("tauri.linux.conf.json must not be there", "tauri.package.conf.json: ");

  const wrong = run("x");
  assert.match(wrong.stderr, /^usage: /);
  assert.equal(wrong.status, 1);
});
