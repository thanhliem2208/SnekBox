const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function createThemeContext() {
  const attributes = new Map();
  const listeners = new Map();
  const toggle = { setAttribute: (key, value) => attributes.set(`toggle:${key}`, value) };
  const media = { matches: false, addEventListener: (name, handler) => listeners.set(name, handler) };
  const context = {
    window: { matchMedia: () => media },
    document: {
      documentElement: { setAttribute: (key, value) => attributes.set(key, value) },
      querySelector: selector => selector === '#theme-toggle-btn' ? toggle : null
    },
    localStorage: { getItem: () => null }
  };
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../mystack/apps/desktop/ui/components/store.js'), 'utf8'), context);
  return { app: context.window.MyStack, attributes, toggle, media, listeners };
}

test('system theme follows OS changes while preserving the selected preference', () => {
  const { app, attributes, media, listeners } = createThemeContext();
  app.applyTheme('system');
  assert.equal(attributes.get('data-theme'), 'dark');
  media.matches = true;
  listeners.get('change')();
  assert.equal(attributes.get('data-theme'), 'light');
  assert.equal(app.state.themePreference, 'system');
  assert.equal(attributes.get('toggle:aria-label'), 'Chuyển Dark Mode');
  media.matches = false;
  listeners.get('change')();
  assert.equal(attributes.get('data-theme'), 'dark');
});

test('explicit theme ignores OS changes and exposes the next action accessibly', () => {
  const { app, attributes, toggle, media, listeners } = createThemeContext();
  app.applyTheme('light');
  media.matches = false;
  listeners.get('change')();
  assert.equal(attributes.get('data-theme'), 'light');
  assert.equal(toggle.textContent, '☾');
  app.applyTheme('dark');
  assert.equal(attributes.get('toggle:aria-label'), 'Chuyển Light Mode');
  app.applyTheme('unsupported');
  assert.equal(app.state.themePreference, 'dark');
});
