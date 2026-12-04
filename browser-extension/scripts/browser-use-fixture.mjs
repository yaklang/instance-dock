import { createServer } from 'node:http';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';

const style = `body{min-height:3000px;padding:32px;font:16px system-ui}main{max-width:540px}label{display:block;margin:8px 0}output{display:block}footer{margin-top:1350px}`;
const fields = `<label>Message <input id="message"></label>
  <label>Notes <textarea id="notes"></textarea></label>
  <label>Priority <select id="priority"><option value="low">Low</option><option value="high">High</option></select></label>
  <label><input id="flag" type="checkbox"> Flag</label>
  <button type="submit">Save</button>`;

const setups = {
  plain: `
    const form = document.querySelector('form');
    form.innerHTML = ${JSON.stringify(fields)};
    const controls = document.querySelector('main');
    controls.insertAdjacentHTML('beforeend', '<button id="pointer">Pointer action</button><a href="/destination" target="_blank" id="cancelled">Cancel link</a>');
    controls.querySelector('#pointer').addEventListener('pointerdown', event => event.currentTarget.dataset.received = 'pointer');
    controls.querySelector('#cancelled').addEventListener('click', event => {
      event.preventDefault();
      event.stopPropagation();
      event.currentTarget.dataset.received = 'click';
    });
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const {message, notes, priority, flag} = Object.fromEntries([...form.elements].filter(el => el.id).map(el => [el.id, el]));
      document.querySelector('output').textContent = JSON.stringify([message.value, notes.value, priority.value, flag.checked]);
    });
  `,
  react: `
    import React, {useState} from 'react';
    import {createRoot} from 'react-dom/client';
    function App() {
      const [message, setMessage] = useState('');
      const [notes, setNotes] = useState('');
      const [priority, setPriority] = useState('low');
      const [flag, setFlag] = useState(false);
      const [saved, setSaved] = useState('');
      return <><form onSubmit={event => {
        event.preventDefault();
        setSaved(JSON.stringify([message, notes, priority, flag]));
      }}>
        <label>Message <input value={message} onChange={event => setMessage(event.target.value)}/></label>
        <label>Notes <textarea value={notes} onChange={event => setNotes(event.target.value)}/></label>
        <label>Priority <select value={priority} onChange={event => setPriority(event.target.value)}>
          <option value="low">Low</option><option value="high">High</option>
        </select></label>
        <label><input type="checkbox" checked={flag} onChange={event => setFlag(event.target.checked)}/> Flag</label>
        <button type="submit">Save</button>
      </form><output>{saved}</output>
      <button id="pointer" onPointerDown={event => event.currentTarget.dataset.received = 'pointer'}>Pointer action</button>
      <a id="cancelled" href="/destination" target="_blank" onClick={event => {
        event.preventDefault(); event.currentTarget.dataset.received = 'click';
      }}>Cancel link</a></>;
    }
    createRoot(document.querySelector('main')).render(<App/>);
  `,
  vue: `
    import {createApp} from 'vue/dist/vue.esm-bundler.js';
    createApp({
      data() { return {message: '', notes: '', priority: 'low', flag: false, saved: ''}; },
      methods: { save() { this.saved = JSON.stringify([this.message, this.notes, this.priority, this.flag]); } },
      template: \`<form @submit.prevent="save">
        <label>Message <input v-model="message"></label>
        <label>Notes <textarea v-model.lazy="notes"></textarea></label>
        <label>Priority <select v-model="priority"><option value="low">Low</option><option value="high">High</option></select></label>
        <label><input type="checkbox" v-model="flag"> Flag</label>
        <button type="submit">Save</button>
      </form><output>{{ saved }}</output>
      <button id="pointer" @mousedown="$event.currentTarget.dataset.received = 'pointer'">Pointer action</button>
      <a id="cancelled" href="/destination" target="_blank" @click.stop.prevent="$event.currentTarget.dataset.received = 'click'">Cancel link</a>\`,
    }).mount('main');
  `,
};

export async function startBrowserUseFixture() {
  const bundles = new Map();
  for (const [name, contents] of Object.entries(setups)) {
    const result = await build({
      stdin: {contents, loader: 'jsx', resolveDir: fileURLToPath(new URL('..', import.meta.url))},
      bundle: true,
      write: false,
      define: { 'process.env.NODE_ENV': '"production"' },
    });
    bundles.set(name, result.outputFiles[0].text);
  }
  const server = createServer((request, response) => {
    const path = new URL(request.url, 'http://127.0.0.1').pathname.slice(1);
    if (path === 'workflow-interrupted') {
      request.socket.destroy();
      return;
    }
    if (path === 'workflow-unavailable' || path === 'workflow-optimistic') {
      response.statusCode = path === 'workflow-unavailable' ? 503 : 200;
      response.setHeader('Content-Type', 'application/json');
      response.end('{"saved":false}');
      return;
    }
    if (path === 'embedded') {
      response.setHeader('Content-Type', 'text/html; charset=utf-8');
      response.end(`<!doctype html><title>Embedded fixture</title>
        <iframe title="Application" src="/embedded-form" width="560" height="410"></iframe>
        <iframe title="Other origin" src="http://localhost:${server.address().port}/embedded-form" width="240" height="120"></iframe>`);
      return;
    }
    if (path === 'embedded-form') {
      response.setHeader('Content-Type', 'text/html; charset=utf-8');
      response.end(`<!doctype html><title>Application form</title><style>body {min-height:1200px}</style>
        <label>Applicant <input></label>
        <button id="prepare">Prepare application</button>
        <dialog><button id="confirm">Confirm application</button></dialog>
        <output></output>
        <script>
          const prepare = document.querySelector('#prepare');
          const confirm = document.querySelector('#confirm');
          prepare.addEventListener('click', () => {
            prepare.replaceWith(prepare.cloneNode(true));
            confirm.disabled = true;
            setTimeout(() => { confirm.disabled = false; }, 250);
            document.querySelector('dialog').showModal();
          });
          let writes = 0;
          confirm.addEventListener('click', () => {
            document.querySelector('dialog').close();
            document.querySelector('output').textContent = 'Application ' + document.querySelector('input').value + ' #' + ++writes;
            void fetch('/workflow-unavailable', { method: 'POST' });
          });
        </script>`);
      return;
    }
    if (path.endsWith('.js') && bundles.has(path.slice(0, -3))) {
      response.setHeader('Content-Type', 'text/javascript; charset=utf-8');
      response.end(bundles.get(path.slice(0, -3)));
      return;
    }
    response.setHeader('Content-Type', 'text/html; charset=utf-8');
    const form = bundles.has(path)
      ? `<main><form></form><output></output></main><script src="/${path}.js"></script>
         <a href="/destination" target="_blank">Open another tab</a>
         <button id="disabled" disabled>Disabled</button>
         <label>Read only <input readonly aria-label="Read only"></label>
         <button id="replace" onclick="this.replaceWith(this.cloneNode(true))">Replace control</button>
         <footer><button>Scroll target</button></footer>`
      : `<main><label>Marker <input id="marker"></label>
         <button id="apply" onclick="this.dataset.clicks = Number(this.dataset.clicks || 0) + 1">Apply</button></main>`;
    response.end(`<!doctype html><meta charset="utf-8"><title>Browser Use ${path}</title><style>${style}</style>${form}`);
  });
  await new Promise((ready) => server.listen(0, '127.0.0.1', ready));
  return {
    origin: `http://127.0.0.1:${server.address().port}`,
    close: () => new Promise((done) => server.close(done)),
  };
}
