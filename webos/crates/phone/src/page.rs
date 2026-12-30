//! What the phone shows, after the Android app's page.

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title}</title><style>{CSS}</style></head><body><main><h1>{title}</h1>{body}</main></body></html>"
    )
}

pub fn expired() -> String {
    page("This page has closed", "<p>Open <b>Add from phone</b> on your TV again, and use the address it shows.</p>")
}

pub fn added(code: &str, what: &str) -> String {
    let what = escape(what);
    page("Added to your TV", &format!("<p>{what}</p><p><a href=\"/{code}\">Add another playlist</a></p>"))
}

pub fn failed(code: &str, why: &str) -> String {
    let why = escape(why);
    let back = format!("<p><a href=\"/{code}\" onclick=\"history.back(); return false\">Go back</a></p>");
    page("Nothing was added", &format!("<p>{why}</p>{back}"))
}

pub fn form(code: &str) -> String {
    page("Add a playlist to Tellycine", &FORM.replace("CODE", code))
}

const FORM: &str = r#"
<p class="note">Your phone has to be on the same network as your TV. What you type goes straight to the TV.</p>
<form method="post" action="/CODE/add">
  <fieldset class="types">
    <label><input type="radio" name="type" value="xtream" checked> Xtream / Dispatcharr</label>
    <label><input type="radio" name="type" value="m3u"> M3U link</label>
    <label><input type="radio" name="type" value="file"> Playlist file</label>
  </fieldset>
  <div data-for="xtream">
    <label>Server<input name="server" inputmode="url" autocapitalize="off" autocorrect="off" placeholder="http://example.com:8080"></label>
    <label>Username<input name="username" autocapitalize="off" autocorrect="off"></label>
    <label>Password<input name="password" type="password" autocomplete="off"></label>
  </div>
  <div data-for="m3u" hidden>
    <label>Playlist link<input name="url" inputmode="url" autocapitalize="off" autocorrect="off" placeholder="http://example.com/playlist.m3u"></label>
  </div>
  <div data-for="file" hidden>
    <label>Playlist file<input id="file" type="file" accept=".m3u,.m3u8,audio/x-mpegurl,application/x-mpegurl,text/plain,*/*"></label>
  </div>
  <label>Name (optional)<input name="name">
    <span>Give the name of a playlist that's already on the TV to change it.</span></label>
  <div id="guides">
    <label>XMLTV guide link (optional)<input name="guide" inputmode="url" autocapitalize="off" autocorrect="off">
      <span>Only if the playlist or provider doesn't have a guide of its own.</span></label>
  </div>
  <button type="button" class="more" id="more">+ Add another guide link</button>
  <label class="tick"><input type="checkbox" name="combine" value="1"> Also use the playlist's or provider's own guide
    <span>Unticked, the links above are used instead of it.</span></label>
  <button id="send">Add to TV</button>
  <p class="note" id="wait" hidden>Checking it works. A big playlist can take a minute…</p>
</form>
<script>
  const form = document.forms[0], send = document.getElementById('send'), wait = document.getElementById('wait');
  const type = () => form.querySelector('input[name=type]:checked').value;
  const show = () => document.querySelectorAll('[data-for]').forEach(d => d.hidden = d.dataset.for !== type());
  const busy = on => { send.disabled = on; wait.hidden = !on; };
  form.querySelectorAll('input[name=type]').forEach(r => r.addEventListener('change', show));
  addEventListener('pageshow', () => { show(); busy(false); });
  document.getElementById('more').addEventListener('click', () => {
    const label = document.createElement('label'), input = document.createElement('input');
    label.textContent = 'XMLTV guide link ' + (document.querySelectorAll('input[name=guide]').length + 1);
    Object.assign(input, { name: 'guide', inputMode: 'url', autocapitalize: 'off' });
    label.append(input);
    document.getElementById('guides').append(label);
    input.focus();
  });
  form.addEventListener('submit', async e => {
    busy(true);
    if (type() !== 'file') return;
    e.preventDefault();
    const file = document.getElementById('file').files[0];
    if (!file) { busy(false); alert('Choose a playlist file first.'); return; }
    const fields = new URLSearchParams();
    for (const [name, value] of new FormData(form)) if (!['username', 'password', 'server', 'url'].includes(name)) fields.append(name, value);
    fields.append('filename', file.name);
    try {
      const answer = await fetch('/CODE/file?' + fields, { method: 'POST', body: file });
      const page = new DOMParser().parseFromString(await answer.text(), 'text/html');
      history.pushState(null, '');
      addEventListener('popstate', () => location.reload());
      document.querySelector('main').replaceWith(page.querySelector('main'));
    } catch {
      busy(false);
      alert("The TV didn't answer. Is Add from phone still open on it?");
    }
  });
</script>
"#;

const CSS: &str = "
:root { color-scheme: dark; }
body { margin: 0; background: #17130e; color: #ebe1d9; font: 16px/1.45 system-ui, sans-serif; }
main { max-width: 520px; margin: 0 auto; padding: 24px 16px 48px; overflow-wrap: anywhere; }
h1 { font-size: 22px; margin: 8px 0 12px; }
.note { color: #d3c4b4; font-size: 14px; }
fieldset { border: 0; padding: 0; margin: 16px 0; display: flex; flex-wrap: wrap; gap: 8px; }
fieldset label { display: flex; align-items: center; gap: 6px; background: #2e2924; padding: 10px 12px;
  border-radius: 12px; margin: 0; color: #ebe1d9; }
[type=radio] { margin: 0; accent-color: #ffb951; }
label { display: block; margin: 12px 0; font-size: 14px; color: #d3c4b4; }
label span { display: block; margin-top: 4px; font-size: 13px; }
input:not([type=radio]):not([type=checkbox]) { display: block; width: 100%; box-sizing: border-box; margin-top: 6px;
  padding: 12px; border-radius: 10px; border: 1px solid #4f4539; background: #1f1b16; color: #ebe1d9; font-size: 16px; }
button { margin-top: 16px; width: 100%; padding: 14px; border: 0; border-radius: 24px; background: #ffb951; color: #462a00;
  font-size: 16px; font-weight: 600; }
button:disabled { opacity: .5; }
button.more { width: auto; margin-top: 0; padding: 10px 16px; background: #2e2924; color: #ffb951; }
.tick { display: grid; grid-template-columns: auto 1fr; gap: 2px 10px; align-items: center; color: #ebe1d9; }
.tick input { width: 20px; height: 20px; margin: 0; accent-color: #ffb951; }
.tick span { grid-column: 2; color: #d3c4b4; }
a { color: #ffb951; }
";
