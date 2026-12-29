import test from 'node:test';
import assert from 'node:assert/strict';
import {
  serviceState,
  portOf,
  secondaryPortOf,
  configKeyOf,
  selectDashboardServices,
  countServiceScope,
  computeCpuPercent,
  parseLogLine,
  mergeLogTail,
  buildLogTabs
} from './helpers.js';

const settings = {
  apachePort: 80,
  mysqlPort: 3306,
  databaseServer: 'mariadb',
  phpRuntime: 'php84'
};

test('serviceState distinguishes missing, runtime, and runnable states', () => {
  assert.equal(serviceState({ installed: false, type: 'service', state: 'stopped' }), 'missing');
  assert.equal(serviceState({ installed: true, type: 'runtime', state: 'stopped' }), 'runtime');
  assert.equal(serviceState({ installed: true, type: 'service', state: 'running' }), 'running');
  assert.equal(serviceState({ installed: true, type: 'service', state: '' }), 'stopped');
});

test('portOf and secondaryPortOf resolve service ports accurately', () => {
  assert.equal(portOf({ id: 'apache' }, settings), 80);
  assert.equal(portOf({ id: 'mariadb' }, settings), 3306);
  assert.equal(portOf({ id: 'mysql' }, settings), 3306);
  assert.equal(portOf({ id: 'nginx', port: '8088' }, settings), 8088);
  assert.equal(portOf({ id: 'redis', port: 6379 }, settings), 6379);
  assert.equal(portOf({ id: 'mailpit', port: 8025 }, settings), 8025);
  assert.equal(portOf({ id: 'php84' }, settings), null);
  assert.equal(secondaryPortOf({ id: 'mailpit' }), 'SMTP :1025');
  assert.equal(secondaryPortOf({ id: 'nginx' }), '');
});

test('configKeyOf maps only supported Rust config keys', () => {
  assert.equal(configKeyOf({ id: 'apache', type: 'service' }, settings), 'httpd.conf');
  assert.equal(configKeyOf({ id: 'mariadb', type: 'service' }, settings), 'my.ini');
  assert.equal(configKeyOf({ id: 'mysql', type: 'service' }, settings), null);
  assert.equal(configKeyOf({ id: 'php84', type: 'runtime', kind: 'php' }, settings), 'php.ini');
  assert.equal(configKeyOf({ id: 'php83', type: 'runtime', kind: 'php' }, settings), null);
  assert.equal(configKeyOf({ id: 'node22', type: 'runtime', kind: 'node' }, settings), null);
  assert.equal(configKeyOf({ id: 'nginx', type: 'service' }, settings), null);
});

test('selectDashboardServices and countServiceScope respect DB selection and active outside processes', () => {
  const all = [
    { id: 'apache', name: 'Apache', type: 'service', installed: true, state: 'running' },
    { id: 'mariadb', name: 'MariaDB', type: 'service', installed: true, state: 'running' },
    { id: 'mysql', name: 'MySQL', type: 'service', installed: true, state: 'stopped' },
    { id: 'redis', name: 'Redis', type: 'service', installed: false, state: 'stopped' },
    { id: 'php84', name: 'PHP 8.4', type: 'runtime', kind: 'php', installed: true, state: 'stopped' },
    { id: 'php83', name: 'PHP 8.3', type: 'runtime', kind: 'php', installed: true, state: 'stopped' },
    { id: 'node22', name: 'Node.js 22', type: 'runtime', kind: 'node', installed: true, state: 'stopped' },
    { id: 'mod_fcgid', name: 'mod_fcgid', type: 'runtime', kind: 'apache-module', installed: true, state: 'stopped' },
    { id: 'composer', name: 'Composer', type: 'tool', kind: 'tool', installed: true, state: 'stopped' }
  ];

  const selected = selectDashboardServices(all, settings).map(s => s.id);
  assert.deepEqual(selected, ['apache', 'mariadb']);

  const scope = countServiceScope(selected.map(id => all.find(s => s.id === id)).filter(s => s.type === 'service'), settings);
  assert.deepEqual(scope, { running: 2, total: 2 });

  const withActiveMysql = all.map(s => s.id === 'mysql' ? { ...s, state: 'running' } : s);
  const selectedWithMysql = selectDashboardServices(withActiveMysql, settings);
  assert.ok(selectedWithMysql.some(s => s.id === 'mysql'));
  const scopeWithMysql = countServiceScope(selectedWithMysql.filter(s => s.type === 'service'), settings);
  assert.deepEqual(scopeWithMysql, { running: 3, total: 3 });
});

test('computeCpuPercent handles direct value, missing samples, PID change, and clamped delta', () => {
  assert.equal(computeCpuPercent({ pid: 100, cpuSec: 20, cpuPercent: null }, { pid: 100, cpuSec: 1, now: 0 }, 2500, 8), null);
  assert.equal(computeCpuPercent({ cpuPercent: 12.5 }, null, 1000, 4), 12.5);
  assert.equal(computeCpuPercent({ cpuPercent: 140 }, null, 1000, 4), 100);
  assert.equal(computeCpuPercent({ pid: 100, cpuSec: 1.0 }, null, 1000, 4), null);
  assert.equal(computeCpuPercent({ pid: 200, cpuSec: 2.0 }, { pid: 100, cpuSec: 1.0, now: 1000 }, 2000, 4), null);
  const delta = computeCpuPercent({ pid: 100, cpuSec: 1.5 }, { pid: 100, cpuSec: 1.0, now: 1000 }, 2000, 4);
  assert.equal(delta, 12.5);
  const clamped = computeCpuPercent({ pid: 100, cpuSec: 20 }, { pid: 100, cpuSec: 1.0, now: 1000 }, 1100, 2);
  assert.equal(clamped, 100);
});

test('parseLogLine extracts real timestamps and preserves lines without timestamps', () => {
  assert.deepEqual(parseLogLine('13:09:11.245 [WARN] Slow query detected'), {
    time: '13:09:11.245',
    level: 'warn',
    body: 'Slow query detected'
  });
  assert.deepEqual(parseLogLine('2026-12-28T13:09:11.120Z [ERROR] Connection refused'), {
    time: '13:09:11.120',
    level: 'error',
    body: 'Connection refused'
  });
  assert.deepEqual(parseLogLine('[Mon Dec 28 13:09:11.123456 2026] [error] AH0001: failed'), {
    time: '13:09:11',
    level: 'error',
    body: 'AH0001: failed'
  });
  assert.deepEqual(parseLogLine('[2026-12-28 13:09:11] [INFO] Error handler registered'), {
    time: '13:09:11',
    level: 'info',
    body: 'Error handler registered'
  });
  assert.deepEqual(parseLogLine('Plain log message without timestamp'), {
    time: '—',
    level: 'info',
    body: 'Plain log message without timestamp'
  });
});

test('mergeLogTail deduplicates overlapping log slices', () => {
  assert.deepEqual(mergeLogTail(['a', 'b', 'c'], ['b', 'c', 'd', 'e']), ['d', 'e']);
  assert.deepEqual(mergeLogTail(['a', 'b'], ['a', 'b']), []);
  assert.deepEqual(mergeLogTail([], ['x', 'y']), ['x', 'y']);
  assert.deepEqual(mergeLogTail(['a', 'b'], ['c', 'd']), ['c', 'd']);
});

test('buildLogTabs builds default tabs and includes active clicked service', () => {
  const runnable = [
    { id: 'apache', name: 'Apache 2.4', installed: true },
    { id: 'nginx', name: 'Nginx', installed: true },
    { id: 'mariadb', name: 'MariaDB 11.4', installed: true },
    { id: 'mailpit', name: 'Mailpit', installed: true },
    { id: 'redis', name: 'Redis', installed: false }
  ];
  assert.deepEqual(buildLogTabs(runnable, settings, 'all'), [
    ['all', 'Tất cả'],
    ['apache', 'Apache 2.4'],
    ['nginx', 'Nginx'],
    ['mariadb', 'MariaDB 11.4'],
    ['errors', 'Lỗi']
  ]);
  assert.deepEqual(buildLogTabs(runnable, settings, 'mailpit'), [
    ['all', 'Tất cả'],
    ['apache', 'Apache 2.4'],
    ['nginx', 'Nginx'],
    ['mariadb', 'MariaDB 11.4'],
    ['mailpit', 'Mailpit'],
    ['errors', 'Lỗi']
  ]);
});
