import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const tjsPath = path.join(__dirname, 'krkr-agent.tjs');
const tjsSource = fs.readFileSync(tjsPath, 'utf8');

// 1. Structural brace/bracket/paren balance check (ignoring TJS2 comments and string literals)
function checkBalancedDelimiters(src) {
  const stack = [];
  let i = 0;
  let inSingle = false;
  let inDouble = false;
  let inLineComment = false;
  let inBlockComment = false;
  const pairs = { '{': '}', '[': ']', '(': ')' };
  const closing = new Set(['}', ']', ')']);

  while (i < src.length) {
    const ch = src[i];
    const next = src[i + 1];

    if (inLineComment) {
      if (ch === '\n') inLineComment = false;
      i++;
      continue;
    }
    if (inBlockComment) {
      if (ch === '*' && next === '/') {
        inBlockComment = false;
        i += 2;
        continue;
      }
      i++;
      continue;
    }
    if (inSingle) {
      if (ch === '\\') {
        i += 2;
        continue;
      }
      if (ch === "'") inSingle = false;
      i++;
      continue;
    }
    if (inDouble) {
      if (ch === '\\') {
        i += 2;
        continue;
      }
      if (ch === '"') inDouble = false;
      i++;
      continue;
    }

    if (ch === '/' && next === '/') {
      inLineComment = true;
      i += 2;
      continue;
    }
    if (ch === '/' && next === '*') {
      inBlockComment = true;
      i += 2;
      continue;
    }
    if (ch === "'") {
      inSingle = true;
      i++;
      continue;
    }
    if (ch === '"') {
      inDouble = true;
      i++;
      continue;
    }

    if (pairs[ch]) {
      stack.push(pairs[ch]);
    } else if (closing.has(ch)) {
      const expected = stack.pop();
      assert.equal(ch, expected, `Unbalanced delimiter '${ch}' at offset ${i}`);
    }
    i++;
  }

  assert.equal(stack.length, 0, `Unclosed delimiters remaining: ${stack.join('')}`);
}

checkBalancedDelimiters(tjsSource);

// 2. Symbol & RPC anchor check
const requiredAnchors = [
  '__okmKrkrTranslateStr',
  '__okmKrkrExtractKsLines',
  '__okmKrkrStripTags',
  '__okmKrkrExtractAttr',
  '__okmJsonEncode',
  '__okmJsonParse',
  '__okmTrim',
  'krkr.status',
  'store.list',
  'lock.set',
  'script.eval',
  'params["staged"]',
  'params["commit"]',
  'params["abort"]',
  'params["txId"]',
  'staged transaction not initialized',
  'staged txId mismatch',
];
for (const anchor of requiredAnchors) {
  assert.ok(tjsSource.includes(anchor), `Missing expected anchor in krkr-agent.tjs: ${anchor}`);
}

// 3. Transpile pure TJS2 helper functions into a sandboxed JS vm context & test behavior
function extractTjsFunction(src, fnName) {
  const sig = `function ${fnName}(`;
  const start = src.indexOf(sig);
  assert.ok(start >= 0, `Function ${fnName} not found`);
  const braceStart = src.indexOf('{', start);
  assert.ok(braceStart >= 0, `Opening brace for ${fnName} not found`);

  let depth = 0;
  let i = braceStart;
  let inDouble = false;
  let inSingle = false;
  while (i < src.length) {
    const ch = src[i];
    if (inDouble) {
      if (ch === '\\') { i += 2; continue; }
      if (ch === '"') inDouble = false;
    } else if (inSingle) {
      if (ch === '\\') { i += 2; continue; }
      if (ch === "'") inSingle = false;
    } else {
      if (ch === '"') inDouble = true;
      else if (ch === "'") inSingle = true;
      else if (ch === '{') depth++;
      else if (ch === '}') {
        depth--;
        if (depth === 0) {
          return src.slice(start, i + 1);
        }
      }
    }
    i++;
  }
  throw new Error(`Unclosed function ${fnName}`);
}

function tjsHelperToJs(code) {
  return code
    .replace(/\(string\)([A-Za-z_][A-Za-z0-9_]*)/g, 'String($1)')
    .replace(/#([A-Za-z_][A-Za-z0-9_]*)/g, '$1.charCodeAt(0)')
    .replace(/typeof\s+([A-Za-z_][A-Za-z0-9_]*)\s*(==|!=)\s*"String"/g, 'typeof $1 $2= "string"')
    .replace(/\.substring\(/g, '.substr(');
}

const helperNames = [
  '__okmTrim',
  '__okmJsonEscape',
  '__okmKrkrIsSingleJunkChar',
  '__okmKrkrStripTags',
  '__okmKrkrExtractAttr',
];

const sandbox = {};
const combinedJs = helperNames.map((n) => tjsHelperToJs(extractTjsFunction(tjsSource, n))).join('\n\n');
vm.runInNewContext(combinedJs, sandbox);

assert.equal(sandbox.__okmTrim('  \t こんにちは \r\n '), 'こんにちは');
assert.equal(sandbox.__okmJsonEscape('a"b\\c\nd'), '"a\\"b\\\\c\\nd"');

assert.equal(sandbox.__okmKrkrIsSingleJunkChar('。'), true);
assert.equal(sandbox.__okmKrkrIsSingleJunkChar('あ'), true);
assert.equal(sandbox.__okmKrkrIsSingleJunkChar('剣'), false);
assert.equal(sandbox.__okmKrkrIsSingleJunkChar('AB'), false);

assert.equal(sandbox.__okmKrkrStripTags('[r][font size=20]ようこそ[p]'), 'ようこそ');
assert.equal(
  sandbox.__okmKrkrExtractAttr('[link storage="first.ks" text="はじめる"]', 'text'),
  'はじめる',
);
assert.equal(
  sandbox.__okmKrkrExtractAttr('[jump storage=next.ks]', 'storage'),
  'next.ks',
);

console.log('krkr-agent.test.mjs: ALL TESTS PASSED');
