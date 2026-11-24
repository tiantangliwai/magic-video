/* Magic Video PWA · 离线视频缓存 Service Worker
 *
 * 目标：iPhone 在 WiFi 下提前把视频缓存到本机，之后地铁/飞机上可离线播放。
 * 约束：iOS Safari 对 Cache Storage 有严格配额（通常每站点 ~几百 MB，且低电量/存储紧张时会清理），
 *      所以不能承诺「无限缓存」：每次写入前用 navigator.storage.estimate() 检查，
 *      分片拉取（与服务端 MAX_RANGE_BYTES 对齐），失败即停并如实报错。
 *
 * 缓存键：把 /video/<id> 的响应按 2MB 分片存为 /__mvchunk/<id>/<start>，
 *        拦截播放请求时按 Range 拼回 206/200。字幕 VTT 另存原 URL。
 * 控制消息：{action:'cache-video', fileId, token} → 通过 MessagePort 回 progress/done。
 */
'use strict';

var CACHE = 'magic-video-offline-v1';
var CHUNK = 2 * 1024 * 1024;
var SHELL = ['/', '/app.js', '/style.css', '/pwa.js', '/pwa.css', '/player.html',
             '/manifest.webmanifest', '/icon-192.png', '/icon-512.png'];

self.addEventListener('install', function (e) {
  e.waitUntil(caches.open(CACHE).then(function (c) {
    return Promise.all(SHELL.map(function (u) {
      return c.add(u).catch(function () {});
    }));
  }).then(function () { return self.skipWaiting(); }));
});

self.addEventListener('activate', function (e) {
  e.waitUntil(self.clients.claim());
});

function post(port, data) { try { port.postMessage(data); } catch (e) {} }

function chunkUrl(id, start) { return '/__mvchunk/' + id + '/' + start; }

// ---- 缓存播放请求：命中分片则拼回 206 ----
self.addEventListener('fetch', function (e) {
  var url = new URL(e.request.url);
  if (e.request.method !== 'GET') return;
  if (/\/video\/\d+$/.test(url.pathname)) {
    e.respondWith(fromChunks(e.request, url));
    return;
  }
  if (url.pathname.indexOf('/api/subtitle/') === 0) {
    e.respondWith(caches.match(e.request).then(function (hit) {
      return hit || fetch(e.request).then(function (r) {
        if (r.ok) { var cp = r.clone(); caches.open(CACHE).then(function (c) { c.put(e.request, cp); }); }
        return r;
      });
    }));
  }
});

function wantedRange(request, total) {
  var h = request.headers.get('Range');
  if (!h) return { start: 0, end: total - 1, partial: false };
  var m = /^bytes=(\d*)-(\d*)$/.exec(h.trim());
  if (!m) return { start: 0, end: total - 1, partial: false };
  var start, end;
  if (m[1]) {
    start = parseInt(m[1], 10);
    end = m[2] ? parseInt(m[2], 10) : total - 1;
  } else {
    var suffix = m[2] ? parseInt(m[2], 10) : 0;
    start = Math.max(0, total - suffix);
    end = total - 1;
  }
  if (!isFinite(start) || start < 0 || start >= total) return null;
  end = Math.min(end, total - 1);
  if (end < start) return null;
  return { start: start, end: end, partial: true };
}

async function fromChunks(request, url) {
  var id = url.pathname.split('/').pop();
  var token = url.searchParams.get('token') || '';
  var cache = await caches.open(CACHE);
  // 元信息里存了总长度
  var metaReq = new Request('/__mvchunk/' + id + '/meta');
  var meta = await cache.match(metaReq);
  if (!meta) return fetch(request);
  var total = parseInt(await meta.text(), 10);
  if (!isFinite(total) || total <= 0) return fetch(request);
  var range = wantedRange(request, total);
  if (!range) return fetch(request);
  var startChunk = Math.floor(range.start / CHUNK) * CHUNK;
  var endChunk = Math.floor(range.end / CHUNK) * CHUNK;
  var parts = [];
  for (var off = startChunk; off <= endChunk; off += CHUNK) {
    var hit = await cache.match(chunkUrl(id, off));
    if (!hit) return fetch(request);  // 缺片 → 回源
    parts.push(await hit.arrayBuffer());
  }
  var blob = new Blob(parts, { type: 'video/mp4' });
  var from = range.start - startChunk;
  var to = from + (range.end - range.start) + 1;
  var body = blob.slice(from, to);
  var headers = new Headers({
    'Content-Type': 'video/mp4',
    'Accept-Ranges': 'bytes',
    'Content-Length': String(body.size),
    'Cache-Control': 'private, max-age=31536000'
  });
  if (range.partial) headers.set('Content-Range', 'bytes ' + range.start + '-' + range.end + '/' + total);
  return new Response(body, { status: range.partial ? 206 : 200, headers: headers });
}

// ---- 后台分片预缓存 ----
async function cacheVideo(fileId, token, port) {
  var id = String(fileId);
  var url = '/video/' + encodeURIComponent(id) + '?token=' + encodeURIComponent(token);
  try {
    var head = await fetch(url, { method: 'HEAD' });
    if (!head.ok) throw new Error('视频信息读取失败（HTTP ' + head.status + '）');
    var total = parseInt(head.headers.get('Content-Length') || '0', 10);
    if (!isFinite(total) || total <= 0) throw new Error('服务未返回文件大小');
    var est = navigator.storage && navigator.storage.estimate ? await navigator.storage.estimate() : null;
    if (est && est.quota && total > est.quota * 0.75) {
      throw new Error('视频 ' + Math.round(total / 1048576) + 'MB 超过本机可用缓存空间，未开始下载');
    }
    var cache = await caches.open(CACHE);
    await cache.put('/__mvchunk/' + id + '/meta', new Response(String(total)));
    var done = 0;
    for (var off = 0; off < total; off += CHUNK) {
      var end = Math.min(off + CHUNK - 1, total - 1);
      var r = await fetch(url, { headers: { Range: 'bytes=' + off + '-' + end } });
      if (!r.ok && r.status !== 206) throw new Error('分片下载失败（HTTP ' + r.status + '）');
      var buf = await r.arrayBuffer();
      await cache.put(chunkUrl(id, off), new Response(buf, {
        headers: { 'Content-Type': 'application/octet-stream' }
      }));
      done += buf.byteLength;
      post(port, { type: 'cache-progress', text: '已缓存 ' + Math.round(done / 1048576) +
        ' / ' + Math.round(total / 1048576) + ' MB' });
    }
    // 顺带缓存字幕
    var subList = await fetch('/api/subtitles?id=' + encodeURIComponent(id) +
      '&token=' + encodeURIComponent(token));
    if (subList.ok) {
      var j = await subList.json();
      var cands = (j.result && j.result.subtitles) || [];
      for (var i = 0; i < cands.length; i++) {
        try {
          var vtt = await fetch('/api/subtitle/' + id + '/' + i + '?token=' + encodeURIComponent(token));
          if (vtt.ok) await cache.put('/api/subtitle/' + id + '/' + i + '?token=' +
            encodeURIComponent(token), vtt.clone());
        } catch (e) {}
      }
    }
    post(port, { type: 'cache-done', ok: true });
  } catch (e) {
    post(port, { type: 'cache-done', ok: false, error: (e && e.message) || String(e) });
  }
}

self.addEventListener('message', function (e) {
  var d = e.data || {};
  if (d.action === 'cache-video') {
    if (!e.ports || !e.ports[0]) return;
    cacheVideo(d.fileId, d.token, e.ports[0]);
  } else if (d.action === 'clear-cache') {
    caches.open(CACHE).then(function (c) {
      var id = String(d.fileId || '');
      return c.keys().then(function (keys) {
        return Promise.all(keys.filter(function (k) {
          return k.url.indexOf('/__mvchunk/' + id + '/') >= 0;
        }).map(function (k) { return c.delete(k); }));
      });
    });
  }
});
