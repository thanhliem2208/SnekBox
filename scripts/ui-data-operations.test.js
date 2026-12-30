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
        classList: { toggle() {}, add() {}, remove() {} },
        addEventListener(name, callback) { this[name] = callback; },
        append() {}, replaceChildren() {}, setAttribute() {}, focus() {},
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
  vm.runInNewContext(source, { window: { api, SnekBox }, document });
  SnekBox.modules[module].init();
  return { element, confirmations, notifications };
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
