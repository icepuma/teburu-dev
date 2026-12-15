// Demo host UI driving @teburu/wasm/worker. All UI lives here; Teburu only
// computes and returns structured DTOs/events.
const worker = new Worker(
  new URL('../../packages/teburu-wasm/worker.js', import.meta.url),
  { type: 'module' },
);
let nextId = 1;
const pending = new Map();
const logElement = document.getElementById('log');
let workbookBytes = null;
let emittedBytes = null;

function log(label, value) {
  const text = typeof value === 'string' ? value : JSON.stringify(value, (_, v) => (typeof v === 'bigint' ? Number(v) : v), 2);
  logElement.textContent = `[${label}]\n${text}\n` + logElement.textContent;
}

function call(op, payload = {}, transfer = []) {
  const id = nextId++;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    worker.postMessage({ ...payload, id, op }, transfer);
  });
}

worker.onmessage = (event) => {
  const message = event.data;
  const entry = pending.get(message.id);
  if (!entry) return;
  pending.delete(message.id);
  if (message.ok) entry.resolve(message.result);
  else entry.reject(message.error);
};

async function run(label, task) {
  try {
    const result = await task();
    log(label, result ?? 'ok');
    return result;
  } catch (error) {
    log(`${label} error`, { name: error.name, code: error.code, message: error.message, details: error.details });
    return null;
  }
}

function renderMessages(messages) {
  const container = document.getElementById('messages');
  container.replaceChildren();
  for (const message of messages ?? []) {
    const box = document.createElement('div');
    box.textContent = `${message.title ? `[${message.title}] ` : ''}${message.text}`;
    container.appendChild(box);
  }
}

function renderForms(forms) {
  const container = document.getElementById('forms');
  container.replaceChildren();
  for (const request of forms ?? []) {
    if (request.spec.kind.kind !== 'form') continue;
    const form = request.spec.kind.form;
    const card = document.createElement('fieldset');
    const legend = document.createElement('legend');
    legend.textContent = `${form.title} (request ${request.id})`;
    card.appendChild(legend);
    const inputs = {};
    for (const field of form.fields) {
      const label = document.createElement('label');
      label.textContent = field.label + ' ';
      const input = document.createElement('input');
      input.name = field.name;
      label.appendChild(input);
      card.appendChild(label);
      inputs[field.name] = input;
    }
    const submit = document.createElement('button');
    submit.textContent = form.submit_label || 'Submit';
    submit.addEventListener('click', async () => {
      const fields = {};
      for (const [name, input] of Object.entries(inputs)) {
        fields[name] = { kind: 'text', value: input.value };
      }
      const outcome = await run('provide form', () =>
        call('runtimeProvideInputs', {
          responses: { [request.id]: { kind: 'form', fields } },
        }),
      );
      renderMessages(outcome?.messages);
      renderForms(await call('runtimeForms'));
    });
    card.appendChild(submit);
    container.appendChild(card);
  }
}

function bytesOf(file) {
  return file.arrayBuffer();
}

document.getElementById('file').addEventListener('change', async (event) => {
  const file = event.target.files?.[0];
  if (!file) return;
  const buffer = await bytesOf(file);
  workbookBytes = new Uint8Array(buffer);
  await run('file', () => ({ name: file.name, bytes: workbookBytes.length }));
});

document.getElementById('load').addEventListener('click', () =>
  run('load', async () => {
    if (!workbookBytes) throw { code: 'teburu.invalid_argument', message: 'choose a workbook file first' };
    const copy = workbookBytes.slice().buffer;
    const loaded = await call('load', { bytes: copy }, [copy]);
    return loaded.snapshot;
  }),
);

document.getElementById('recalc').addEventListener('click', () =>
  run('recalculate', () => call('recalculate', {})),
);

document.getElementById('edit').addEventListener('click', () =>
  run('setValue', () => call('setValue', { sheet: 'Sheet1', cell: 'A1', value: 5 })),
);

document.getElementById('emit').addEventListener('click', () =>
  run('emitWorkbook', async () => {
    const bytes = await call('emitWorkbook');
    emittedBytes = new Uint8Array(bytes);
    const report = await call('emissionReport');
    const url = URL.createObjectURL(new Blob([emittedBytes], { type: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet' }));
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = 'emitted.xlsx';
    anchor.textContent = 'download emitted.xlsx';
    document.getElementById('messages').appendChild(anchor);
    return { bytes: emittedBytes.length, report };
  }),
);

document.getElementById('bundle').addEventListener('click', () =>
  run('exportBundle', async () => {
    const json = await call('exportBundle', { format: 'json' });
    const copy = new TextEncoder().encode(json).buffer;
    await call('importBundle', { format: 'json', data: new Uint8Array(copy) });
    return { jsonBytes: json.length, reimported: true };
  }),
);

document.getElementById('runtime').addEventListener('click', () =>
  run('runtimeCreate', async () => {
    if (!workbookBytes) throw { code: 'teburu.invalid_argument', message: 'choose a workbook file first' };
    const manifest = JSON.parse(document.getElementById('manifest').value);
    const copy = workbookBytes.slice().buffer;
    const info = await call('runtimeCreate', { bytes: copy, manifest }, [copy]);
    return info;
  }),
);

document.getElementById('run').addEventListener('click', () =>
  run('runtime run', async () => {
    await call('runtimeSetInputs', { inputs: { quantity: 5, price: 4 } });
    const summary = await call('runtimeRun');
    const validation = await call('runtimeValidate', { options: { mode: 'full', policy: 'lenient' } });
    return { summary, validation: { ok: validation.ok, diagnostics: validation.diagnostics.map((d) => d.code) } };
  }),
);

document.getElementById('prompt').addEventListener('click', () =>
  run('prompt workflow', async () => {
    const outcome = await call('runtimeRunWorkflow', { name: 'prompt' });
    renderMessages(outcome.messages);
    return { state: outcome.state, pendingInputs: outcome.pendingInputs };
  }),
);

document.getElementById('form').addEventListener('click', () =>
  run('form workflow', async () => {
    const outcome = await call('runtimeRunWorkflow', { name: 'form' });
    renderForms(await call('runtimeForms'));
    return { state: outcome.state, pendingForms: outcome.pendingInputs.length };
  }),
);

document.getElementById('answer').addEventListener('click', () =>
  run('provide input', async () => {
    const pending = await call('runtimePending');
    const request = pending.inputs[0];
    if (!request) throw { code: 'teburu.invalid_state', message: 'no pending workflow input' };
    const outcome = await call('runtimeProvideInputs', {
      responses: { [request.id]: request.spec.kind.kind === 'form'
        ? { kind: 'form', fields: { name: { kind: 'text', value: 'Ada' } } }
        : 'Ada' },
    });
    renderMessages(outcome.messages);
    return { state: outcome.state, workflowOutputs: outcome.workflowOutputs };
  }),
);

document.getElementById('vba').addEventListener('click', () =>
  run('workbookVbaProject', () => call('workbookVbaProject')),
);

document.getElementById('macro').addEventListener('click', () =>
  run('vba session + Ask', async () => {
    await call('vbaCreateSession', { options: { host: { deferInputs: true, environment: { MODE: 'demo' }, vfs: {} } } });
    return call('vbaRunMacro', { procedure: 'Ask' });
  }),
);

document.getElementById('macro-answer').addEventListener('click', () =>
  run('vba provideInput', async () => {
    const pending = await call('vbaPending');
    if (!pending) throw { code: 'teburu.invalid_state', message: 'no pending macro input' };
    return call('vbaProvideInput', { requestId: pending.id, value: 'Ada' });
  }),
);

await run('init', () => call('init'));
