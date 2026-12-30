const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

function createView(module, api) {
  const elements = new Map();
  const modes = [];
  function element(id) {
    if (!elements.has(id)) {
      elements.set(id, {
        value: '', textContent: '', dataset: {}, checked: false, hidden: false,
        selectedOptions: [],
        classList: { toggle() {}, add() {}, remove() {} },
        addEventListener(name, callback) { this[name] = callback; },
        querySelector: selector => element(id + selector),
        append() {}, replaceChildren() {}, setAttribute() {}, focus() {}, reset() {},
        showModal() { this.open = true; }, close() { this.open = false; }
      });
    }
    return elements.get(id);
  }
  const confirmations = [];
  const notifications = [];
  const SnekBox = {
    state: { databases: [], current: { sites: [] } },
    modules: {},
    invokeData: action => action(),
    mutate: action => action(),
    makeEl: (tag, className, textContent) => ({ ...element(tag), className, textContent }),
    modal: { confirmAction: config => confirmations.push(config) },
    toast: (...args) => notifications.push(args),
    progress: { emptyState: value => value }
  };
  const document = {
    querySelector: element,
    querySelectorAll: selector => selector === '[data-quick-mode]' ? modes : [],
    addEventListener() {},
    createElement: tag => ({ ...element(tag) })
  };
  const source = fs.readFileSync(path.join(__dirname, '../snekbox/apps/desktop/ui/modules', `${module}.js`), 'utf8');
  const addMode = quickMode => {
    const mode = element(quickMode);
    mode.dataset.quickMode = quickMode;
    modes.push(mode);
    return mode;
  };
  for (const mode of ['changed', 'full', 'assets', 'upload', 'database']) addMode(mode);
  vm.runInNewContext(source, { window: { api, SnekBox }, document, URL });
  SnekBox.modules[module].init();
  return { element, confirmations, notifications, SnekBox };
}

test('Deploy passes the same file options from preview and run, with SQL export separated', async () => {
  const requests = [];
  const { element } = createView('deploy', { deployInspectConflicts: value => requests.push(value) });
  element('#deploy-project-path').value = 'C:/workspace/site';
  element('#deploy-host').value = 'demo.test';
  element('#deploy-user').value = 'demo';
  element('#deploy-db-pass').value = 'demo-password';
  element('#deploy-excludes').value = '*.zip';
  element('#deploy-include-vendor').checked = true;
  element('#deploy-skip-thumbs').checked = true;
  for (const mode of ['changed', 'full', 'assets', 'upload']) {
    element(mode).click();
    await element('#deploy-preview-btn').click();
    await element('#deploy-run-btn').click();
    const [preview, run] = requests.splice(0);
    assert.deepEqual(run.options, preview.options);
    assert.equal(run.options.quickMode, mode);
    assert.deepEqual(Array.from(run.options.excludePatterns), ['*.zip']);
    assert.equal(run.options.includeVendor, true);
    assert.equal(Object.hasOwn(run.options, 'password'), false);
  }
  element('database').click();
  await element('#deploy-preview-btn').click();
  await element('#deploy-run-btn').click();
  assert.equal(requests.length, 1);
  assert.equal(requests[0].options.quickMode, 'database');
});

test('Domain replacement invalidates stale selections and ignores an out-of-order preview', async () => {
  const pending = [];
  const writes = [];
  const { element, confirmations } = createView('database', {
    replaceDomainPreview: (...args) => new Promise(resolve => pending.push({ args, resolve })),
    replaceDomainExecute: (...args) => { writes.push(args); return null; }
  });
  const input = element('#db-rep-db');
  input.value = 'first';
  element('#db-rep-old').value = 'old.test';
  element('#db-rep-new').value = 'new.test';
  const first = element('#db-rep-preview').click();
  input.value = 'second';
  input.change();
  assert.equal(element('#db-rep-run').disabled, true);
  const second = element('#db-rep-preview').click();
  const report = database => ({ database, endpoint: '127.0.0.1:3307', totalRows: 1, matches: [{ table: 'news', column: 'body', count: 1 }] });
  pending[1].resolve(report('second'));
  await second;
  pending[0].resolve(report('first'));
  await first;
  element('#db-rep-run').click();
  assert.match(confirmations[0].description, /second/);
  element('#db-rep-new').value = 'changed.test';
  element('#db-rep-new').input();
  await confirmations[0].onConfirm();
  assert.equal(writes.length, 0);
  assert.equal(element('#db-rep-run').disabled, true);
});

test('Multilang only enables writes after a live scan and retries config independently', async () => {
  let source = 'sql_fallback';
  let writes = 0;
  let configWrites = 0;
  const endpoint = '127.0.0.1:3307';
  const { element } = createView('multilang', {
    multilangScan: args => ({
      ok: true, data: { ...args, source, endpoint, tables: [{ table: 'news', columns: [] }] }
    }),
    multilangPreview: args => ({
      ...args, site: 'site', config: 'C:/workspace/site/config/app.php',
      details: [{ table: 'news', columns: 1, rows: 0 }]
    }),
    multilangExecute: args => {
      assert.equal(args.endpoint, endpoint);
      writes++;
      return { tablesProcessed: 1, columnsCreated: 1 };
    },
    multilangSyncConfig: args => {
      assert.equal(args.config, 'C:/workspace/site/config/app.php');
      configWrites++;
      return configWrites === 1 ? { ok: false, error: 'File in use' } : { ok: true, data: { updated: true } };
    }
  });
  element('#ml-db-input').value = 'cms';
  element('#ml-target-input').value = 'en';
  element('#ml-site-select').value = 'site';
  await element('#ml-scan-btn').click();
  assert.equal(element('#ml-execute').disabled, true);
  source = 'database';
  await element('#ml-scan-btn').click();
  assert.equal(element('#ml-execute').disabled, false);
  await element('#ml-execute').click();
  await element('#ml-confirm-form').submit({ preventDefault() {} });
  assert.equal(writes, 1);
  assert.equal(element('#ml-retry-config').hidden, false);
  await element('#ml-retry-config').click();
  assert.equal(writes, 1);
  assert.equal(configWrites, 2);
  assert.equal(element('#ml-retry-config').hidden, true);
});

test('Scaffold retries failed setup and Composer without creating the project or database again', async () => {
  let creates = 0;
  let siteAttempts = 0;
  let composerAttempts = 0;
  const folder = 'C:/workspace/www/shop_moi';
  const sitePatch = { name: 'shop-moi', enabled: true, path: folder };
  const { element, SnekBox } = createView('scaffold', {
    scaffoldInfo: () => ({
      www: 'C:/workspace/www', sourceRoot: 'C:/workspace/sources', parents: [],
      apachePort: 8080, tld: 'test', sources: { folders: [] }
    }),
    presetsList: async () => ({ ok: true, data: [] }),
    scaffoldPreview: args => {
      assert.equal(args.projectName, 'Shop Mới');
      return folder;
    },
    scaffoldCreate: args => {
      creates++;
      assert.equal(args.expectedDestination, folder);
      assert.equal(args.sourceType, 'blank');
      assert.equal(args.dbName, 'shop_moi');
      return { result: { siteName: 'shop-moi', destDir: folder, dbMode: 'empty', dbName: args.dbName }, sitePatch, siteError: 'Không ghi được vhost' };
    },
    setSite: args => {
      siteAttempts++;
      assert.equal(args.path, folder);
      return { ok: true };
    },
    projectComposer: () => {
      composerAttempts++;
      return composerAttempts === 1 ? { ok: false, error: 'Chưa cài Composer' } : { ok: true };
    },
    state: async () => ({ ok: true, data: {} })
  });
  SnekBox.state.current.settings = { phpRuntime: 'php84' };
  SnekBox.state.current.services = [{ id: 'php84', kind: 'php', installed: true, name: 'PHP 8.4' }];
  element('#scaffold-access-mode').value = 'vhost';
  element('#scaffold-db-mode').value = 'empty';
  await SnekBox.modules.scaffold.open();
  element('#scaffold-project-name').value = 'Shop Mới';
  element('#scaffold-project-name').input();
  element('#scaffold-run-composer').checked = true;
  for (let i = 0; i < 3; i++) {
    await element('#scaffold-next-btn').click();
  }
  await element('#scaffold-form').submit({ preventDefault() {} });
  assert.equal(creates, 1);
  assert.equal(composerAttempts, 0);
  assert.equal(element('#scaffold-retry-btn').hidden, false);
  await element('#scaffold-retry-btn').click();
  assert.equal(siteAttempts, 1);
  assert.equal(composerAttempts, 1);
  assert.equal(element('#scaffold-retry-btn').hidden, false);
  await element('#scaffold-retry-btn').click();
  assert.equal(creates, 1);
  assert.equal(siteAttempts, 1);
  assert.equal(composerAttempts, 2);
  assert.equal(element('#scaffold-retry-btn').hidden, true);
});
