const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function makeClassList(initial = '') {
  const set = new Set(String(initial).split(/\s+/).filter(Boolean));
  return {
    add: (...names) => names.forEach(name => set.add(name)),
    remove: (...names) => names.forEach(name => set.delete(name)),
    toggle(name, force) {
      if (force === undefined) {
        if (set.has(name)) { set.delete(name); return false; }
        set.add(name);
        return true;
      }
      if (force) set.add(name);
      else set.delete(name);
      return force;
    },
    contains: name => set.has(name),
    toString: () => [...set].join(' ')
  };
}

function makeElement(tag, className = '', textContent = '') {
  const attrs = new Map();
  const listeners = new Map();
  const el = {
    tagName: String(tag || 'div').toUpperCase(),
    className,
    classList: makeClassList(className),
    textContent,
    value: '',
    checked: false,
    hidden: false,
    disabled: false,
    label: '',
    dataset: {},
    children: [],
    append(...nodes) { this.children.push(...nodes); },
    appendChild(node) { this.children.push(node); return node; },
    replaceChildren(...nodes) { this.children = nodes; },
    setAttribute(k, v) { attrs.set(k, String(v)); },
    getAttribute(k) { return attrs.get(k); },
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(fn);
    },
    dispatch(type, event = {}) {
      for (const fn of (listeners.get(type) || [])) {
        fn({ stopPropagation() {}, target: el, ...event });
      }
    }
  };
  return el;
}

function createDbContext(storageMap = new Map()) {
  const elements = new Map([
    ['#database-list', makeElement('tbody')],
    ['#db-empty', makeElement('div')],
    ['#db-empty-text', makeElement('span')],
    ['#db-table-wrap', makeElement('div')],
    ['#database-group-prefix', Object.assign(makeElement('input'), { checked: true })],
    ['#database-toggle-groups', makeElement('button')],
    ['#databases-summary', makeElement('span')],
    ['#databases-count', makeElement('span')],
    ['#database-search', Object.assign(makeElement('input'), { value: '' })],
    ['#database-orphan-only', Object.assign(makeElement('input'), { checked: false })],
    ['#sql-editor-db', makeElement('select')],
    ['#db-cmp-a', makeElement('select')],
    ['#db-cmp-b', makeElement('select')],
    ['#db-rep-db', makeElement('select')]
  ]);

  const context = {
    localStorage: {
      getItem: key => storageMap.has(key) ? storageMap.get(key) : null,
      setItem: (key, val) => storageMap.set(key, String(val))
    },
    document: {
      createElement: tag => makeElement(tag),
      createElementNS: (_ns, tag) => makeElement(tag),
      querySelector: sel => elements.get(sel) || null,
      querySelectorAll: () => []
    },
    window: {
      api: {}
    }
  };

  vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../snekbox/apps/desktop/ui/components/store.js'), 'utf8'), context);
  const app = context.window.SnekBox;
  app.makeEl = (tag, cls = '', text = '') => makeElement(tag, cls, text);
  app.button = (label, handler) => {
    const btn = makeElement('button', 'button', label);
    if (handler) btn.addEventListener('click', handler);
    return btn;
  };
  app.formatBytes = bytes => `${bytes} B`;
  app.state.current = {
    settings: { apachePort: 80 },
    sites: [
      { name: 'datthanhdan', dbName: '26t12_datthanhdan_18235' },
      { name: 'erainvest', dbName: '26t12_erainvest_2129526' }
    ]
  };
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../snekbox/apps/desktop/ui/modules/database.js'), 'utf8'), context);
  return { app, mod: app.modules.database, elements, storageMap };
}

function sampleDatabases() {
  return [
    { name: 'mysql', tableCount: 30, sizeBytes: 500, isSystem: true },
    { name: '26t12_erainvest_2129526', tableCount: 12, sizeBytes: 200, isSystem: false },
    { name: '26t12_datthanhdan_18235', tableCount: 10, sizeBytes: 100, isSystem: false },
    { name: '26t10_alpha', tableCount: 5, sizeBytes: 50, isSystem: false },
    { name: '26t10_beta', tableCount: 7, sizeBytes: 70, isSystem: false },
    { name: '26t9_old_a', tableCount: 3, sizeBytes: 30, isSystem: false },
    { name: '26t9_old_b', tableCount: 4, sizeBytes: 40, isSystem: false },
    { name: '26t11_gamma', tableCount: 6, sizeBytes: 60, isSystem: false },
    { name: '26t11_delta', tableCount: 8, sizeBytes: 80, isSystem: false },
    { name: 'single_only', tableCount: 2, sizeBytes: 20, isSystem: false },
    { name: 'amybra', tableCount: 9, sizeBytes: 90, isSystem: false },
    { name: 'aurinix', tableCount: 11, sizeBytes: 110, isSystem: false },
    { name: 'information_schema', tableCount: 40, sizeBytes: 0, isSystem: true }
  ];
}

function textOf(node) {
  return [node.textContent || '', ...(node.children || []).map(textOf)].join('');
}

test('groupDatabasesByPrefix groups prefixes naturally and keeps single/system DBs separate', () => {
  const { mod } = createDbContext();
  const links = {
    '26t12_datthanhdan_18235': ['datthanhdan'],
    '26t12_erainvest_2129526': ['erainvest']
  };
  const { entries, groupKeys } = mod.groupDatabasesByPrefix(sampleDatabases(), links);

  assert.deepEqual([...groupKeys], ['26t9', '26t10', '26t11', '26t12']);
  assert.deepEqual(
    [...entries].map(e => e.type === 'group' ? `group:${e.prefix}` : `item:${e.db.name}`),
    [
      'group:26t9',
      'group:26t10',
      'group:26t11',
      'group:26t12',
      'item:amybra',
      'item:aurinix',
      'item:single_only',
      'item:information_schema',
      'item:mysql'
    ]
  );

  const g12 = entries.find(e => e.type === 'group' && e.key === '26t12');
  assert.equal(g12.totalTables, 22);
  assert.equal(g12.totalSizeBytes, 300);
  assert.equal(g12.linkedCount, 2);
});

test('renderList auto-expands the latest group and persists toggle state', () => {
  const { app, mod, elements, storageMap } = createDbContext();
  app.state.databasesDetailed = sampleDatabases();
  mod.init();
  mod.renderList();

  const tbody = elements.get('#database-list');
  const keys = tbody.children.map(r => r.dataset.dbGroup ? `G:${r.dataset.dbGroup}` : r.dataset.dbParent ? `C:${r.dataset.dbParent}` : 'S');
  assert.deepEqual(keys, [
    'G:26t9',
    'G:26t10',
    'G:26t11',
    'G:26t12',
    'C:26t12',
    'C:26t12',
    'S',
    'S',
    'S',
    'S',
    'S'
  ]);
  assert.equal(elements.get('#databases-summary').textContent, '13 database · 4 nhóm');
  assert.equal(elements.get('#database-toggle-groups').textContent, 'Thu gọn tất cả');

  const g10Row = tbody.children.find(r => r.dataset.dbGroup === '26t10');
  const g10Toggle = g10Row.children[0].children[0];
  g10Toggle.dispatch('click');

  assert.equal(tbody.children.some(r => r.dataset.dbParent === '26t10'), true);
  assert.deepEqual(JSON.parse(storageMap.get('snekbox:db-expanded-groups')).sort(), ['26t10', '26t12']);

  elements.get('#database-toggle-groups').dispatch('click');
  assert.equal(tbody.children.some(r => Boolean(r.dataset.dbParent)), false);
  assert.equal(elements.get('#database-toggle-groups').textContent, 'Mở tất cả');
  assert.deepEqual(JSON.parse(storageMap.get('snekbox:db-expanded-groups')), []);
});

test('search auto-expands matching collapsed groups and checkbox disables grouping', () => {
  const { app, mod, elements, storageMap } = createDbContext();
  app.state.databasesDetailed = sampleDatabases();
  mod.init();
  mod.renderList();

  const search = elements.get('#database-search');
  search.value = '26t10_alpha';
  mod.renderList();

  const tbody = elements.get('#database-list');
  assert.equal(tbody.children.some(r => r.dataset.dbParent === '26t10'), true);
  assert.equal(elements.get('#database-toggle-groups').hidden, true);
  assert.equal(tbody.children.filter(r => r.dataset.dbParent === '26t10').length, 1);

  search.value = '';
  mod.renderList();
  assert.equal(tbody.children.some(r => r.dataset.dbParent === '26t10'), false);
  assert.equal(tbody.children.some(r => r.dataset.dbParent === '26t12'), true);

  const groupCheck = elements.get('#database-group-prefix');
  groupCheck.checked = false;
  groupCheck.dispatch('change');
  assert.equal(storageMap.get('snekbox:db-group-prefix'), 'false');
  assert.equal(tbody.children.some(r => Boolean(r.dataset.dbGroup)), false);
  assert.equal(tbody.children.length, sampleDatabases().length);
  assert.equal(elements.get('#database-toggle-groups').hidden, true);
});

test('populateDbSelects builds optgroups for grouped databases and preserves selection', () => {
  const { app, mod, elements } = createDbContext();
  const items = sampleDatabases();
  app.state.databasesDetailed = items;
  const select = elements.get('#sql-editor-db');
  select.value = '26t10_beta';

  mod.populateDbSelects(items.map(d => d.name));

  assert.equal(select.value, '26t10_beta');
  const groups = select.children.filter(c => c.tagName === 'OPTGROUP');
  assert.deepEqual(groups.map(g => g.label), ['26t9 (2)', '26t10 (2)', '26t11 (2)', '26t12 (2)']);
  const flatOptions = select.children.filter(c => c.tagName === 'OPTION').map(o => o.value);
  assert.deepEqual(flatOptions, ['amybra', 'aurinix', 'single_only', 'information_schema', 'mysql']);
  assert.equal(textOf(groups[1]), '26t10_alpha26t10_beta');
});
