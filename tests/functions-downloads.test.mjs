import { afterEach, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { onRequest } from '../functions/downloads/[[path]].js';

const ORIGINAL_FETCH = globalThis.fetch;

afterEach(() => {
  globalThis.fetch = ORIGINAL_FETCH;
});

function makeContext(method, pathParam, headers = {}) {
  const url = 'https://log.allaganeye.cc/downloads/test';
  return {
    request: new Request(url, { method, headers }),
    params: { path: pathParam },
  };
}

describe('Cloudflare Pages Function: /downloads/[[path]]', () => {
  it('streams a valid .zip asset from GitHub Releases with security headers', async () => {
    const payload = new Uint8Array([0x50, 0x4b, 0x03, 0x04, 0x14, 0x00]);
    let seenUrl = '';
    let seenInit = null;
    globalThis.fetch = async (url, init) => {
      seenUrl = url;
      seenInit = init;
      return new Response(payload, {
        status: 200,
        headers: {
          'Content-Length': String(payload.byteLength),
          ETag: '"abc123"',
        },
      });
    };

    const res = await onRequest(makeContext('GET', ['allaganeye-stats-v0.1.0-win64-portable.zip']));

    assert.equal(
      seenUrl,
      'https://github.com/Idios/allaganeye-stats/releases/download/v0.1.0/allaganeye-stats-v0.1.0-win64-portable.zip',
    );
    assert.equal(seenInit.method, 'GET');
    assert.equal(seenInit.redirect, 'follow');
    assert.equal(res.status, 200);
    assert.equal(res.headers.get('Content-Type'), 'application/zip');
    assert.equal(
      res.headers.get('Content-Disposition'),
      'attachment; filename="allaganeye-stats-v0.1.0-win64-portable.zip"',
    );
    assert.equal(res.headers.get('Content-Length'), String(payload.byteLength));
    assert.equal(res.headers.get('ETag'), '"abc123"');
    assert.equal(res.headers.get('Cache-Control'), 'public, max-age=3600');
    assert.equal(res.headers.get('X-Content-Type-Options'), 'nosniff');
    assert.equal(res.headers.get('X-Frame-Options'), 'DENY');
    assert.equal(res.headers.get('Referrer-Policy'), 'strict-origin-when-cross-origin');
    const body = new Uint8Array(await res.arrayBuffer());
    assert.deepEqual(body, payload);
  });

  it('serves a valid .zip.sha256 asset inline as text/plain', async () => {
    const shaText = 'c2f82bfe1ea45c1114d4f23fc24ac4e1e0f3408f85a420a5f7a4c4ea0a46bb6f  allaganeye-stats-v0.1.0-win64-portable.zip';
    globalThis.fetch = async (url) => {
      assert.equal(
        url,
        'https://github.com/Idios/allaganeye-stats/releases/download/v0.1.0/allaganeye-stats-v0.1.0-win64-portable.zip.sha256',
      );
      return new Response(shaText, {
        status: 200,
        headers: { 'Content-Length': String(shaText.length) },
      });
    };

    const res = await onRequest(
      makeContext('GET', ['allaganeye-stats-v0.1.0-win64-portable.zip.sha256']),
    );
    assert.equal(res.status, 200);
    assert.equal(res.headers.get('Content-Type'), 'text/plain; charset=utf-8');
    assert.equal(
      res.headers.get('Content-Disposition'),
      'inline; filename="allaganeye-stats-v0.1.0-win64-portable.zip.sha256"',
    );
    assert.equal(await res.text(), shaText);
  });

  it('forwards HEAD requests and returns empty body with headers', async () => {
    let seenMethod = '';
    globalThis.fetch = async (_url, init) => {
      seenMethod = init.method;
      return new Response(null, {
        status: 200,
        headers: { 'Content-Length': '5486634', ETag: '"xyz"' },
      });
    };

    const res = await onRequest(
      makeContext('HEAD', ['allaganeye-stats-v0.1.0-win64-portable.zip']),
    );
    assert.equal(seenMethod, 'HEAD');
    assert.equal(res.status, 200);
    assert.equal(res.body, null);
    assert.equal(res.headers.get('Content-Length'), '5486634');
    assert.equal(res.headers.get('ETag'), '"xyz"');
  });

  it('forwards Range header and returns 206 partial response headers', async () => {
    let seenRange = '';
    globalThis.fetch = async (_url, init) => {
      seenRange = init.headers.get('Range');
      return new Response(new Uint8Array([0x50, 0x4b]), {
        status: 206,
        headers: {
          'Content-Range': 'bytes 0-1/5486634',
          'Accept-Ranges': 'bytes',
          'Content-Length': '2',
        },
      });
    };

    const res = await onRequest(
      makeContext('GET', ['allaganeye-stats-v0.1.0-win64-portable.zip'], {
        Range: 'bytes=0-1',
      }),
    );
    assert.equal(seenRange, 'bytes=0-1');
    assert.equal(res.status, 206);
    assert.equal(res.headers.get('Content-Range'), 'bytes 0-1/5486634');
    assert.equal(res.headers.get('Accept-Ranges'), 'bytes');
    assert.equal(res.headers.get('Content-Length'), '2');
  });

  it('rejects invalid paths and filenames with 404 without calling fetch', async () => {
    let fetchCalled = false;
    globalThis.fetch = async () => {
      fetchCalled = true;
      return new Response('should not run', { status: 200 });
    };

    const invalidCases = [
      [],
      ['a', 'b'],
      ['../secret.zip'],
      ['other-v0.1.0.zip'],
      ['allaganeye-stats-v0.1.0-win64-portable.zip.exe'],
    ];

    for (const pathParam of invalidCases) {
      const res = await onRequest(makeContext('GET', pathParam));
      assert.equal(res.status, 404, `expected 404 for ${JSON.stringify(pathParam)}`);
      assert.equal(res.headers.get('Cache-Control'), 'no-store');
      assert.equal(res.headers.get('X-Content-Type-Options'), 'nosniff');
    }
    assert.equal(fetchCalled, false);
  });

  it('rejects disallowed HTTP methods with 405 without calling fetch', async () => {
    let fetchCalled = false;
    globalThis.fetch = async () => {
      fetchCalled = true;
      return new Response('should not run', { status: 200 });
    };

    for (const method of ['POST', 'DELETE']) {
      const res = await onRequest(
        makeContext(method, ['allaganeye-stats-v0.1.0-win64-portable.zip']),
      );
      assert.equal(res.status, 405);
      assert.equal(res.headers.get('Allow'), 'GET, HEAD');
      assert.equal(res.headers.get('X-Content-Type-Options'), 'nosniff');
    }
    assert.equal(fetchCalled, false);
  });

  it('returns 404 with short cache when upstream asset does not exist', async () => {
    globalThis.fetch = async () => new Response('Not Found', { status: 404 });

    const res = await onRequest(
      makeContext('GET', ['allaganeye-stats-v9.9.9-win64-portable.zip']),
    );
    assert.equal(res.status, 404);
    assert.equal(res.headers.get('Cache-Control'), 'public, max-age=60');
  });

  it('returns 502 with no-store on upstream 500 or network failure', async () => {
    globalThis.fetch = async () => new Response('Error', { status: 500 });
    const res500 = await onRequest(
      makeContext('GET', ['allaganeye-stats-v0.1.0-win64-portable.zip']),
    );
    assert.equal(res500.status, 502);
    assert.equal(res500.headers.get('Cache-Control'), 'no-store');

    globalThis.fetch = async () => {
      throw new Error('network down');
    };
    const resErr = await onRequest(
      makeContext('GET', ['allaganeye-stats-v0.1.0-win64-portable.zip']),
    );
    assert.equal(resErr.status, 502);
    assert.equal(resErr.headers.get('Cache-Control'), 'no-store');
  });
});
