const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

function loadUi(context, file) {
  const source = readFileSync(join(__dirname, '../snekbox/apps/desktop/ui', file), 'utf8');
  vm.runInNewContext(source, context);
}

function turn() {
  return new Promise(resolve => setImmediate(resolve));
}

test('poller coalesces repeated wakeups during one slow request', async () => {
  let counter = 0;
  const timers = new Map();
  const context = {
    window: {},
    setTimeout(fn) { timers.set(++counter, fn); return counter; },
    clearTimeout(id) { timers.delete(id); }
  };
  loadUi(context, 'components/store.js');
  const requests = [];
  const poller = context.window.SnekBox.createPoller(
    () => new Promise(resolve => requests.push(resolve)), 2500
  );
  poller.setEnabled(true);
  for (let i = 0; i < 50; i++) {
    poller.setEnabled(false);
    poller.setEnabled(true);
    poller.wake();
  }
  assert.equal(requests.length, 1);
  requests[0]();
  await turn();
  assert.equal(timers.size, 1);
  const [id, tick] = timers.entries().next().value;
  timers.delete(id);
  tick();
  assert.equal(requests.length, 2);
  poller.setEnabled(false);
  requests[1]();
  await turn();
  assert.equal(timers.size, 0);
});

test('project log refresh ignores an earlier visit and limits the retained groups', async () => {
  function element(textContent = '') {
    return {
      textContent,
      children: [],
      append(...children) { this.children.push(...children); },
      replaceChildren(...children) { this.children = children; },
      addEventListener() {}
    };
  }

  function allText(node) {
    return [node.textContent, ...node.children.map(allText)].join(' ');
  }

  const elements = new Map();
  const requests = [];
  const context = {
    setTimeout,
    clearTimeout,
    document: {
      hidden: false,
      createElement: () => element(),
      querySelectorAll: () => [],
      querySelector(selector) {
        if (!elements.has(selector)) elements.set(selector, element());
        return elements.get(selector);
      }
    },
    window: {
      api: {
        projectDetail: async name => ({ ok: true, data: { site: { name, type: 'php' } } }),
        projectMarkOpened: async () => ({ ok: true }),
        projectLogsRead: payload => new Promise(resolve => requests.push({ payload, resolve }))
      }
    }
  };
  loadUi(context, 'components/store.js');
  const app = context.window.SnekBox;
  app.showView = view => { app.state.activeView = view; };
  app.progress = { emptyState: () => element() };
  loadUi(context, 'modules/project-detail.js');
  await app.modules.projectDetail.open('A', 'logs');
  await app.modules.projectDetail.open('B', 'logs');
  await app.modules.projectDetail.open('A', 'logs');
  assert.equal(requests.length, 1);

  requests[0].resolve({ ok: true, data: { siteName: 'A', ignoredOtherSites: 99 } });
  await turn();
  assert.equal(requests.length, 2);
  assert.equal(requests[1].payload.name, 'A');
  assert.doesNotMatch(allText(elements.get('#pd-logs-body')), /99/);
  const projectGroups = Array.from({ length: 90 }, (_, index) => ({
    key: String(index), count: 1, severity: 'error',
    message: `log-number-${String(index).padStart(3, '0')}`,
    lastSeen: new Date(Date.UTC(2026, 0, 1, 0, 0, index)).toISOString()
  }));
  projectGroups.push({ key: 'large', message: 'large-group-marker', rawSample: 'ế'.repeat(200_000), count: 1 });
  requests[1].resolve({ ok: true, data: { siteName: 'A', ignoredOtherSites: 5, projectGroups } });
  await turn();
  const rendered = allText(elements.get('#pd-logs-body'));
  assert.match(rendered, /5/);
  assert.match(rendered, /log-number-089/);
  assert.doesNotMatch(rendered, /log-number-009|large-group-marker/);
  assert.equal([...rendered.matchAll(/log-number-\d+/g)].length, 80);

  await app.modules.projectDetail.open('A', 'logs');
  projectGroups[0].lastSeen = '2027-01-01T00:00:00.000Z';
  requests[2].resolve({ ok: true, data: { projectGroups: [projectGroups[0], { ...projectGroups[90], lastSeen: '2028-01-01T00:00:00.000Z' }] } });
  await turn();
  const refreshed = allText(elements.get('#pd-logs-body'));
  assert.match(refreshed, /log-number-000/);
  assert.doesNotMatch(refreshed, /large-group-marker/);
});

test('log view polls with the last cursor and stops scheduling while hidden', async () => {
  const elements = new Map([
    ['#logs-service', { value: 'apache' }],
    ['#log-limit', { value: '100' }],
    ['#log-panel', { textContent: '', scrollTop: 0, scrollHeight: 0, clientHeight: 0 }]
  ]);
  const requests = [];
  const timers = new Map();
  let sequence = 0;
  const context = {
    document: { hidden: false, querySelector: selector => elements.get(selector) || null },
    setTimeout(fn) { timers.set(++sequence, fn); return sequence; },
    clearTimeout(id) { timers.delete(id); },
    window: {
      api: {
        async logsSince(id, cursor, count) {
          requests.push({ id, cursor, count });
          return {
            ok: true,
            data: cursor ? { cursor, lines: [] } : { cursor: { offset: 10 }, lines: ['Apache started'] }
          };
        }
      }
    }
  };
  loadUi(context, 'components/store.js');
  loadUi(context, 'modules/logs.js');
  const app = context.window.SnekBox;
  app.state.activeView = 'logs';
  app.modules.logs.syncPolling();
  await turn();
  const [id, tick] = timers.entries().next().value;
  timers.delete(id);
  await tick();
  assert.deepEqual(requests.map(request => request.cursor), [null, { offset: 10 }]);
  assert.equal(elements.get('#log-panel').textContent, 'Apache started');
  elements.get('#logs-service').value = 'mariadb';
  elements.get('#log-limit').value = '500';
  await app.modules.logs.loadLogs();
  assert.deepEqual(requests[2], { id: 'mariadb', cursor: null, count: 500 });
  context.document.hidden = true;
  app.modules.logs.syncPolling();
  assert.equal(timers.size, 0);
});

test('dashboard resources skip collapsed and hidden samples', async () => {
  const resources = { open: false };
  const storageLabel = {};
  const requests = [];
  const timers = new Map();
  let sequence = 0;
  const context = {
    document: {
      hidden: false,
      querySelector: selector => ({ '#dash-resources': resources, '#dash-storage-sub': storageLabel })[selector]
    },
    setTimeout(fn) { timers.set(++sequence, fn); return sequence; },
    clearTimeout(id) { timers.delete(id); },
    window: {
      api: {
        telemetrySystem: () => new Promise(resolve => requests.push({ kind: 'system', resolve })),
        async telemetryStorage() {
          requests.push({ kind: 'storage' });
          return { ok: true, data: { estimated: true, wwwBytes: 1024, databaseBytes: 2048 } };
        }
      }
    }
  };
  loadUi(context, 'components/store.js');
  loadUi(context, 'modules/dashboard.js');
  const dashboard = context.window.SnekBox.modules.dashboard;
  dashboard.startPolling();
  assert.equal(requests.length, 0);

  resources.open = true;
  dashboard.startPolling();
  context.document.hidden = true;
  dashboard.startPolling();
  requests[0].resolve(null);
  await turn();
  assert.deepEqual(requests.map(request => request.kind), ['system']);
  assert.equal(timers.size, 0);

  context.document.hidden = false;
  dashboard.startPolling();
  requests[1].resolve(null);
  await turn();
  assert.deepEqual(requests.map(request => request.kind), ['system', 'system', 'storage']);
  assert.match(storageLabel.textContent, /^Ước tính/);
  dashboard.stopPolling();
  assert.equal(timers.size, 0);
});

test('last view retries a newer selection of the same view after a failed save', async () => {
  const requests = [];
  const timers = new Map();
  let sequence = 0;
  const context = {
    Event,
    document: {
      body: { removeAttribute() {} },
      addEventListener() {},
      querySelector: () => ({ addEventListener() {}, setAttribute() {} }),
      querySelectorAll: () => []
    },
    setTimeout(fn) { timers.set(++sequence, fn); return sequence; },
    clearTimeout(id) { timers.delete(id); },
    window: {
      dispatchEvent() {},
      api: {
        state: () => new Promise(() => {}),
        saveLastView: view => new Promise(resolve => requests.push({ view, resolve }))
      }
    }
  };
  loadUi(context, 'components/store.js');
  loadUi(context, 'app.js');
  const app = context.window.SnekBox;
  app.state.current = { settings: { lastView: 'dashboard' } };
  app.showView('sites');
  const [id, tick] = timers.entries().next().value;
  timers.delete(id);
  const firstSave = tick();
  app.showView('logs');
  app.showView('sites');
  assert.equal(requests.length, 1);
  requests[0].resolve({ ok: false });
  await firstSave;
  assert.deepEqual(requests.map(request => request.view), ['sites', 'sites']);
  requests[1].resolve({ ok: true });
  await turn();
  assert.equal(app.state.current.settings.lastView, 'sites');
});

test('view benchmark waits for data and ignores a superseded view', async () => {
  const frames = [];
  const measurements = [];
  let now = 10;
  let loaded;
  const context = {
    Event,
    performance: { now: () => now },
    requestAnimationFrame: callback => frames.push(callback),
    document: {
      hidden: false,
      body: { removeAttribute() {} },
      addEventListener() {},
      querySelector: () => ({ addEventListener() {}, setAttribute() {} }),
      querySelectorAll: () => []
    },
    window: {
      __SNEKBOX_BENCHMARK__: true,
      dispatchEvent() {},
      api: {
        state: () => new Promise(() => {}),
        benchmarkViewReady: (milliseconds, startup) => measurements.push({ milliseconds, startup })
      }
    }
  };
  loadUi(context, 'components/store.js');
  const app = context.window.SnekBox;
  app.modules.database = { loadDatabases: () => new Promise(resolve => { loaded = resolve; }) };
  loadUi(context, 'app.js');
  app.showView('databases');
  await turn();
  assert.equal(frames.length, 0);

  now = 20;
  app.showView('sites');
  loaded();
  await turn();
  now = 50;
  while (frames.length) frames.shift()();
  assert.deepEqual(measurements, [{ milliseconds: 30, startup: false }]);
});
