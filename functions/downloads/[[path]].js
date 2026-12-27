const GITHUB_OWNER = 'Idios';
const GITHUB_REPO = 'allaganeye-stats';
const ALLOWED_ASSET_RE = /^allaganeye-stats-v(\d+\.\d+\.\d+)-win64-portable\.zip(\.sha256)?$/;

const BASE_SECURITY_HEADERS = {
  'X-Content-Type-Options': 'nosniff',
  'X-Frame-Options': 'DENY',
  'Referrer-Policy': 'strict-origin-when-cross-origin',
};

export async function onRequest(context) {
  const { request, params } = context;

  if (request.method !== 'GET' && request.method !== 'HEAD') {
    return new Response('Method Not Allowed', {
      status: 405,
      headers: {
        Allow: 'GET, HEAD',
        'X-Content-Type-Options': 'nosniff',
      },
    });
  }

  const raw = params?.path;
  const segments = Array.isArray(raw) ? raw : raw ? [raw] : [];
  if (segments.length !== 1) {
    return new Response('Not Found', {
      status: 404,
      headers: {
        'Cache-Control': 'no-store',
        'X-Content-Type-Options': 'nosniff',
      },
    });
  }

  const fileName = segments[0];
  const match = ALLOWED_ASSET_RE.exec(fileName);
  if (!match) {
    return new Response('Not Found', {
      status: 404,
      headers: {
        'Cache-Control': 'no-store',
        'X-Content-Type-Options': 'nosniff',
      },
    });
  }

  const version = match[1];
  const isSha256 = Boolean(match[2]);
  const upstreamUrl = `https://github.com/${GITHUB_OWNER}/${GITHUB_REPO}/releases/download/v${version}/${fileName}`;

  const upstreamHeaders = new Headers();
  const rangeHeader = request.headers.get('Range');
  if (rangeHeader) {
    upstreamHeaders.set('Range', rangeHeader);
  }

  let upstream;
  try {
    upstream = await fetch(upstreamUrl, {
      method: request.method,
      redirect: 'follow',
      headers: upstreamHeaders,
    });
  } catch {
    return new Response('Bad Gateway', {
      status: 502,
      headers: {
        'Cache-Control': 'no-store',
        'X-Content-Type-Options': 'nosniff',
      },
    });
  }

  if (upstream.status === 404) {
    return new Response('Not Found', {
      status: 404,
      headers: {
        'Cache-Control': 'public, max-age=60',
        'X-Content-Type-Options': 'nosniff',
      },
    });
  }

  if (upstream.status !== 200 && upstream.status !== 206) {
    return new Response('Bad Gateway', {
      status: 502,
      headers: {
        'Cache-Control': 'no-store',
        'X-Content-Type-Options': 'nosniff',
      },
    });
  }

  const headers = new Headers(BASE_SECURITY_HEADERS);
  headers.set('Content-Type', isSha256 ? 'text/plain; charset=utf-8' : 'application/zip');
  headers.set(
    'Content-Disposition',
    isSha256 ? `inline; filename="${fileName}"` : `attachment; filename="${fileName}"`,
  );
  headers.set('Cache-Control', 'public, max-age=3600');

  for (const name of ['Content-Length', 'ETag', 'Content-Range', 'Accept-Ranges']) {
    const val = upstream.headers.get(name);
    if (val) {
      headers.set(name, val);
    }
  }

  return new Response(request.method === 'HEAD' ? null : upstream.body, {
    status: upstream.status,
    headers,
  });
}
