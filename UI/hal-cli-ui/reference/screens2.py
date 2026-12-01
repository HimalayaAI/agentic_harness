"""HAL CLI — full UX state inventory (screens 08+)."""
import sys, os
from kit import *
import sprites as Y
from screens import home, session, edit_permission, summit, done, sheet, boot_frame, OUT

R = 40
SON, OPUS, HAIKU = 'claude-sonnet-5-5', 'claude-opus-5-5', 'claude-haiku-5-5'
LOCAL = 'himalaya-gemma4-4b-it'
SCREENS = []


def screen(name, title, features):
    def deco(fn):
        SCREENS.append((name, title, features, fn)); return fn
    return deco


# ============================================================ SETUP & BACKENDS
@screen('08_onboarding', 'First run — sign in & pick an inference backend',
        ['HAL SSO sign-in', 'Managed key (IAM)', 'Personal API key', 'Local model', 'Hybrid routing'])
def onboarding(f=0):
    t = Term(COLS, R)
    t.box(1, 1, COLS - 2, 36, BORDER, title='Welcome to HAL', rtitle='step 2 of 3')
    Y.draw(t, 4, 3, 'keys', f)
    t.put(40, 3, 'Signed in with HAL SSO', WHITE, bold=True)
    t.segs(40, 4, [('anisha@himalayaai.org  ', FG)]); role(t, 63, 4, 'Researcher')
    t.put(40, 6, 'How should HAL run models for you?', WHITE, bold=True)
    items = [('Managed Claude key', 'issued by your HAL admin · budget $120/mo · Sonnet, Haiku', True),
             ('My own Anthropic API key', 'stored in the OS keychain · billed to you', False),
             ('Local model on this machine', 'llama.cpp · vLLM · Ollama — no tokens billed', False),
             ('Hybrid  (recommended)', 'local first, route hard tasks to Claude with your OK', False)]
    for i, (a, b, ok) in enumerate(items):
        y = 8 + i * 3
        sel = i == 3
        if sel:
            t.fill(40, y, 68, 2, mix(NAVY, TURQ, .14))
        t.segs(40, y, [('❯ ' if sel else '  ', TURQ, True), (f'{i + 1}. ', DIM), (a, WHITE if sel else FG, sel)])
        t.put(45, y + 1, b, DIM)
        if ok:
            badge(t, 98, y, 'ready', NAVY, OK)
    t.put(40, 21, 'Detected on this machine', WHITE, bold=True)
    kv(t, 40, 22, 'GPU', 'NVIDIA RTX 4090 · 24 GB', note='CUDA 12.6')
    kv(t, 40, 23, 'runtime', 'llama.cpp b4410', note='vLLM not found · Ollama 0.6.2')
    kv(t, 40, 24, 'models', f'{LOCAL} (Q6_K)', note='himalayagpt-0.5b-it')
    kv(t, 40, 25, 'claude', 'Claude Code CLI found', note='can be used through /claude')
    t.put(4, 28, 'Admin policy for Researchers', WHITE, bold=True)
    t.segs(4, 29, [('✓ ', OK), ('Claude Sonnet / Haiku   ', FG), ('✓ ', OK), ('local models   ', FG), ('✓ ', OK), ('web tools   ', FG),
                   ('✗ ', BAD), ('Opus (request access)   ', DIM), ('✗ ', BAD), ('computer use', DIM)])
    t.put(4, 31, 'You can change this any time with /backend. Your key never leaves this machine unencrypted.', FAINT)
    t.put(4, 33, '↑↓ choose   ⏎ continue   esc back', FAINT)
    status(t, 39, [('◆ ', TURQ), ('setup', FG), ('  ·  HAL internal', DIM)], 'step 2/3 ')
    return t


@screen('09_api_key', 'Personal API key entry, validation and token counting',
        ['Personal API key', 'Token counting', 'Cost estimate before send'])
def api_key(f=0):
    t = Term(COLS, R); header(t, model=SON)
    t.box(1, 2, COLS - 2, 15, BORDER, title='/backend  ·  own API key')
    t.put(4, 4, 'Paste an Anthropic API key', WHITE, bold=True)
    t.fill(4, 6, 70, 1, PANEL); t.put(5, 6, 'sk-ant-api03-••••••••••••••••••••••••••••••••••Qx7A', FG, PANEL)
    toast(t, 4, 8, 70, 'ok', 'Key works', 'personal org · tier 3 · opus, sonnet, haiku')
    kv(t, 4, 11, 'stored in', 'macOS Keychain', note='encrypted at rest')
    kv(t, 4, 12, 'billing', 'your personal org', note='usage visible to admin')
    t.put(4, 14, '⏎ save   t test again   esc cancel', FAINT)
    Y.draw(t, 76, 4, 'keys', f)
    # token counting
    user(t, 19, 'summarise @papers/belebele.pdf and @data/flores_npi.jsonl against our tokenizer results')
    t.box(1, 21, COLS - 2, 11, BORDER, title='◆ before sending', rtitle='token count · free')
    rows = [['system + tools', '4,102', ''], ['belebele.pdf  (14 pages)', '21,880', 'cached'], ['flores_npi.jsonl  (1,012 lines)', '38,410', ''],
            ['conversation', '2,240', 'cached']]
    table(t, 4, 22, [('input', 34, 'l'), ('tokens', 10, 'r'), ('', 8, 'l')], rows)
    t.segs(4, 29, [('total ', DIM), ('66,632 tokens', WHITE, True), ('   ≈ ', DIM), ('$0.14', TURQ, True), (' on sonnet  ·  ', DIM), ('$0.00', OK, True), (' on local', DIM)])
    t.segs(4, 30, [('tip ', VIOLET_L), ('a teammate already summarised belebele.pdf — use /commons to skip 21.9k tokens', DIM)])
    prompt(t, 33, 'summarise @papers/belebele.pdf and @data/flores_npi.jsonl …', ph=False)
    status(t, 39, [('◆ ', TURQ), ('own key', FG), ('  ·  ' + SON, DIM)], 'ctx ▰▱▱▱▱▱▱▱▱▱ 7% ')
    return t


@screen('10_local_inference', 'Local model running · hybrid escalation to Claude',
        ['Local model', 'Hybrid routing', 'Escalate to Claude (permission)', 'Message streaming'])
def local(f=0):
    t = Term(COLS, R); header(t, model=LOCAL + ' · local')
    user(t, 2, 'explain why our fertility metric differs from the one in the IndicBERT paper')
    stage(t, 4, 14, 'hearth', '◆ local inference', [('Running on the home hearth  ', TURQ, True), (LOCAL, WHITE)],
          [[('GPU  ', DIM)], [('VRAM ', DIM)], [('ctx  ', DIM)], '',
           [('streaming ', DIM), ('Fertility here is tokens per whitespace word, while the paper', FG)],
           [('          ', DIM), ('divides by Unicode grapheme clusters, so conjuncts count as one…', FG)]], f, rt='0.00 $ · no tokens billed')
    meter(t, 45, 7, 30, .78); t.put(77, 7, '78%  · 64 °C', DIM)
    meter(t, 45, 8, 30, .62, BLUE_L); t.put(77, 8, '14.9 / 24 GB', DIM)
    meter(t, 45, 9, 30, .21, CYAN); t.put(77, 9, '6.8k / 32k', DIM)
    t.put(40, 10, '86 tok/s  ·  first token 120 ms  ·  llama.cpp Q6_K', FAINT)
    # escalation
    t.box(1, 19, COLS - 2, 13, TURQ, title='◆ route up to Claude?', tfg=TURQ)
    t.put(4, 21, 'The local model is unsure (low confidence on 3 claims) and the paper is 41 pages.', FG)
    t.put(4, 22, 'Hybrid policy suggests sending this step to Claude.', FG)
    rows = [[('local  ' + LOCAL, FG), ('free', OK), ('~40 s', FG), ('may miss details', DIM)],
            [('claude ' + SON, WHITE, True), ('≈ $0.21', TURQ), ('~12 s', FG), ('reads full PDF with citations', DIM)]]
    table(t, 4, 24, [('model', 30, 'l'), ('cost', 9, 'r'), ('time', 7, 'r'), ('note', 30, 'l')], rows)
    opts(t, 4, 28, ['Send this step to Claude', 'Keep it local', 'Always route papers over 20 pages to Claude'], 0, 70)
    prompt(t, 33, 'queue a follow-up…')
    status(t, 39, [('◆ ', TURQ), ('hybrid', FG), ('  ·  local → claude on request', DIM)], 'ctx ▰▰▱▱▱▱▱▱▱▱ 21% ')
    return t


@screen('11_model_settings', '/model — model, effort, thinking, fast mode, tier, residency',
        ['Model picker', 'Effort', 'Per-message effort', 'Adaptive thinking', 'Extended thinking', 'Preserved thinking',
         'Fast mode', 'Service tiers', 'Data residency', 'Role locks'])
def model_settings(f=0):
    t = Term(COLS, R); header(t, model=SON)
    t.box(1, 2, 54, 30, BORDER, title='/model')
    ms = [('claude-opus-5-5', 'most capable', 'locked', 'Researcher: request access'),
          ('claude-sonnet-5-5', 'balanced  ·  default', 'sel', ''),
          ('claude-haiku-5-5', 'fastest, cheapest', '', ''),
          (LOCAL, 'local · free', '', 'RTX 4090'),
          ('himalayagpt-0.5b-it', 'local · tiny', '', '')]
    for i, (m, d, st, n) in enumerate(ms):
        y = 4 + i * 2
        if st == 'sel':
            t.fill(3, y, 50, 1, mix(NAVY, TURQ, .15))
        t.segs(4, y, [('❯ ' if st == 'sel' else '  ', TURQ, True), (m, FAINT if st == 'locked' else (WHITE if st == 'sel' else FG), st == 'sel')])
        if st == 'locked':
            t.rput(52, y, '🔒' if False else 'locked', BAD)
        t.put(6, y + 1, d + ('  · ' + n if n else ''), DIM if st != 'locked' else FAINT)
    t.put(4, 15, 'effort', WHITE, bold=True)
    lv = ['low', 'medium', 'high', 'max']
    x = 4
    for i, l in enumerate(lv):
        if i == 2:
            x = badge(t, x, 16, l, NAVY, TURQ) + 1
        else:
            x = t.put(x, 16, f' {l} ', DIM if i < 3 else FAINT) + 1
    t.put(4, 17, 'max is locked for Researchers', FAINT)
    t.put(4, 19, 'thinking', WHITE, bold=True)
    t.segs(4, 20, [('◉ ', TURQ), ('adaptive', WHITE), ('   Claude decides whether and how much', DIM)])
    t.segs(4, 21, [('○ ', DIM), ('extended', FG), ('   fixed budget  ', DIM), ('16k', TURQ)])
    t.segs(4, 22, [('○ ', DIM), ('off', FG)])
    t.segs(4, 23, [('✓ ', OK), ('keep earlier thinking when the prefix is unchanged', DIM)])
    t.put(4, 25, 'speed & capacity', WHITE, bold=True)
    t.segs(4, 26, [('fast mode   ', DIM), ('off', FG), ('   up to 2.5× faster output, premium price', FAINT)])
    t.segs(4, 27, [('tier        ', DIM), ('standard', FG), ('   priority locked (Engineer+)', FAINT)])
    t.segs(4, 28, [('inference   ', DIM), ('ap-south (Mumbai)', TURQ), ('   set by admin', FAINT)])
    t.put(4, 30, '↑↓ move  ←→ change  ⏎ apply to session', FAINT)
    # right: per-message effort in a conversation
    t.box(57, 2, 54, 30, BORDER, title='in a conversation')
    user_line = lambda y, s: (t.fill(58, y, 52, 1, PANEL), t.segs(59, y, [('❯ ', TURQ, True), (s, WHITE)]))
    user_line(4, 'rename the variables in pretok.py')
    t.segs(59, 5, [('◆ ', VIOLET_L), ('effort low  ·  no thinking  ·  0.8s', DIM)])
    tool(t, 6, '▱', 'edit', 'src/tokenizer/pretok.py', '', x=59)
    t.rput(108, 6, '+6 −6', DIM)
    user_line(9, '/effort high  why does recall drop on matras?')
    t.segs(59, 10, [('◆ ', VIOLET_L), ('effort high  ·  thought 11.2s', DIM)])
    t.put(61, 11, 'Per-message effort keeps the prompt cache —', FAINT)
    t.put(61, 12, 'only this turn changes.', FAINT)
    t.segs(59, 14, [('cache ', DIM), ('✓ hit 92%', OK), ('  after the switch', DIM)])
    t.put(59, 16, 'thinking blocks', WHITE, bold=True)
    t.segs(59, 17, [('▸ ', TURQ), ('Thought for 11.2s', DIM), ('  ctrl+o expand', FAINT)])
    t.segs(59, 18, [('▸ ', TURQ), ('Reused 2 earlier thinking blocks', DIM), ('  preserved', FAINT)])
    t.segs(59, 20, [('extended  ', DIM)]); meter(t, 69, 20, 26, 9.2 / 16); t.put(97, 20, '9.2k / 16k', DIM)
    toast(t, 59, 23, 50, 'warn', 'Fast mode costs more', 'about 6× the price per output token on this model')
    toast(t, 59, 26, 50, 'bad', 'Opus is locked for your role', 'press r to request access from an admin')
    prompt(t, 33)
    status(t, 39, [('◆ ', TURQ), (SON, FG), ('  ·  effort high · adaptive', DIM)], 'tier standard · ap-south ')
    return t


# ============================================================ IAM
@screen('12_admin_users', 'hal admin — members, roles, keys, spend; single out a user',
        ['Managed IAM', 'Issue/revoke per-user Claude keys', 'Single out (suspend/restrict) a member', 'Roles: Intern/Researcher/Engineer/Admin'])
def admin_users(f=0):
    t = Term(COLS, R); header(t, model='admin console', who='sanjay', r='Admin')
    t.segs(2, 2, [('hal admin', WHITE, True), ('  ›  members', DIM)])
    t.segs(54, 2, [('18 members · 4 guests  ', FG), ('$1,284 / $3,000', TURQ), (' this month', DIM)])
    meter(t, 60, 3, 49, 1284 / 3000)
    rows = []
    data = [('Anisha', 'Researcher', 'active', 212, 400, 'sonnet haiku local', '2m'),
            ('Bibek', 'Engineer', 'active', 488, 600, 'all', 'now'),
            ('Prakriti', 'Researcher', 'active', 151, 400, 'sonnet haiku local', '1h'),
            ('Sujan', 'Intern', 'cap hit', 50, 50, 'haiku local', '3h'),
            ('Rojina', 'Intern', 'active', 18, 50, 'haiku local', '20m'),
            ('Kiran', 'Engineer', 'suspended', 302, 600, 'all', '2d'),
            ('Manish', 'Researcher', 'no key', 0, 400, '—', '—'),
            ('Sanjay', 'Admin', 'active', 63, 1000, 'all', 'now'),
            ('Aarav', 'Guest', 'BYO', 0, 0, 'own key · local', '1d')]
    for n, r_, st, sp, cap, m, la in data:
        stc = {'active': OK, 'cap hit': WARN, 'suspended': BAD, 'no key': DIM, 'BYO': ROLE['Guest']}[st]
        rows.append([(n, WHITE, True), (r_, ROLE[r_], False, 'badge'), (st, stc), (f'${sp}', FG), (f'/ ${cap}', DIM), (m, DIM), (la, DIM)])
    t.fill(2, 10, COLS - 4, 1, mix(NAVY, TURQ, .14))
    y = table(t, 3, 5, [('member', 10, 'l'), ('role', 12, 'l'), ('key', 10, 'l'), ('spend', 6, 'r'), ('cap', 7, 'l'), ('models', 20, 'l'), ('last', 5, 'r')], rows, zebra=False)
    t.put(2, 10, '❯', TURQ, bold=True)
    # side panel: single out
    t.box(1, 17, 66, 17, TURQ, title='◆ Sujan  ·  Intern', tfg=TURQ, rtitle='cap hit 3h ago')
    kv(t, 4, 19, 'key', 'hal_k_7f3…a21', note='issued Nov 3 · expires Feb 3')
    kv(t, 4, 20, 'budget', '$50 / month', note='hard stop')
    kv(t, 4, 21, 'models', 'haiku · local', note='role default')
    kv(t, 4, 22, 'tools', 'read · grep · web', note='bash: ask · computer use: off')
    kv(t, 4, 23, 'mcp', 'github (read)', note='hf-hub · slack: off')
    t.put(4, 25, 'Actions', WHITE, bold=True)
    acts = [('i', 'issue new key'), ('t', 'top up budget'), ('r', 'change role'), ('o', 'override policy'), ('s', 'suspend'),
            ('x', 'revoke key'), ('l', 'view sessions'), ('u', 'usage report')]
    for i, (k, a) in enumerate(acts):
        x = 4 + (i % 4) * 16; y = 26 + i // 4
        t.segs(x, y, [(k, NAVY, True, TURQ if k not in 'sx' else BAD), (' ' + a, FG)])
    t.put(4, 29, 'Singled-out changes apply to Sujan only and override the Intern role.', FAINT)
    t.put(4, 30, 'Every change is written to the audit log.', FAINT)
    Y.draw(t, 72, 18, 'keys', f)
    t.put(70, 31, 'Handing out keys', TURQ, bold=True)
    t.put(70, 32, '/ search  n new member  ⏎ open', FAINT)
    prompt(t, 35, 'ask HAL about the team… e.g. "who is closest to their cap?"')
    status(t, 39, [('◆ ', VIOLET_L), ('admin', FG), ('  ·  himalayaai.org', DIM)], 'audit log on ')
    return t


@screen('13_admin_issue_key', 'Issue a Claude key to one member — key shown once',
        ['Issue per-user Claude key', 'Model allowlist', 'Budget & expiry', 'Session budgets', 'Tool & MCP scopes'])
def admin_issue(f=0):
    t = Term(COLS, R); header(t, model='admin console', who='sanjay', r='Admin')
    t.segs(2, 2, [('hal admin', WHITE, True), ('  ›  members  ›  Manish  ›  issue key', DIM)])
    t.box(1, 4, 70, 30, BORDER, title='Issue key')
    kv(t, 4, 6, 'member', 'Manish', note='manish@himalayaai.org'); role(t, 50, 6, 'Researcher')
    kv(t, 4, 8, 'template', 'Researcher (default)', note='← → to change')
    t.put(4, 10, 'models', DIM)
    for i, (m, on) in enumerate([('opus-5-5', False), ('sonnet-5-5', True), ('haiku-5-5', True), ('local models', True)]):
        t.segs(16 + i * 14, 10, [('▣ ' if on else '□ ', TURQ if on else FAINT), (m, FG if on else DIM)])
    kv(t, 4, 12, 'monthly cap', '$400', note='hard stop at 100% · warn at 80%')
    kv(t, 4, 13, 'per session', '$15', note='session budget')
    kv(t, 4, 14, 'expires', '2027-03-01', note='90 days')
    kv(t, 4, 16, 'tools', 'read write edit grep web bash(ask)', note='')
    kv(t, 4, 17, 'computer', 'off', vfg=DIM)
    kv(t, 4, 18, 'mcp', 'github · hf-hub · notion', note='from org catalog')
    kv(t, 4, 19, 'commons', 'read + write', note='can share findings')
    kv(t, 4, 20, 'residency', 'ap-south', note='org default, locked')
    t.put(4, 22, '⏎ issue   e edit scopes   esc cancel', FAINT)
    t.hline(3, 24, 66, FAINT)
    toast(t, 3, 25, 66, 'ok', 'Key issued to Manish', 'copy now — it will not be shown again')
    t.fill(5, 28, 62, 1, PANEL); t.put(6, 28, 'hal_k_live_2b9e5c0d7a4f41e8b13c9a6d55f0e7c2', WHITE, PANEL, True)
    t.segs(5, 30, [('c', NAVY, True, TURQ), (' copy   ', FG), ('m', NAVY, True, TURQ), (' email to Manish   ', FG), ('q', NAVY, True, TURQ), (' show QR', FG)])
    t.put(5, 32, 'Under the hood: a scoped Claude API key in the HAL workspace,', FAINT)
    t.put(5, 33, 'proxied through the HAL gateway so caps and scopes are enforced.', FAINT)
    Y.draw(t, 75, 6, 'keys', f)
    t.put(74, 19, 'What Manish sees', WHITE, bold=True)
    t.fill(74, 21, 36, 4, PANEL)
    t.segs(75, 21, [('◆ ', TURQ, False, PANEL), ('New key from your admin', WHITE, True, PANEL)])
    t.put(75, 22, 'sonnet · haiku · local · $400/mo', DIM, PANEL)
    t.put(75, 23, 'run  hal login --key  to start', TURQ, PANEL)
    status(t, 39, [('◆ ', VIOLET_L), ('admin', FG), ('  ·  issuing key', DIM)], 'audit log on ')
    return t


@screen('14_admin_roles', 'Role policies — Guest / Intern / Researcher / Engineer / Admin',
        ['Role policy matrix', 'Permission policies', 'Effort & model limits per role'])
def admin_roles(f=0):
    t = Term(COLS, R); header(t, model='admin console', who='sanjay', r='Admin')
    t.segs(2, 2, [('hal admin', WHITE, True), ('  ›  roles & policies', DIM)])
    cols = ['Guest', 'Intern', 'Researcher', 'Engineer', 'Admin']
    x0, dx = 32, 16
    for i, c in enumerate(cols):
        role(t, x0 + i * dx, 4, c)
    rows = [('models', ['BYO · local', 'haiku · local', '+ sonnet', '+ opus', 'all']),
            ('who pays', ['guest (BYO)', 'org', 'org', 'org', 'org']),
            ('monthly cap (org)', ['$0 — none', '$50', '$400', '$600', '$1,000']),
            ('max effort', ['their key', 'medium', 'high', 'max', 'max']),
            ('read · grep · web', ['✓', '✓', '✓', '✓', '✓']),
            ('auto mode (no prompts)', ['✓ default on', '✗', 'edits only', '✓ sandbox', '✓']),
            ('write · edit', ['✓ auto', 'ask', '✓', '✓', '✓']),
            ('bash', ['✓ auto', 'ask', 'ask', '✓ sandbox', '✓']),
            ('computer / browser use', ['✓ own device', '✗', 'ask', 'ask', '✓']),
            ('claude code bridge', ['✓ own login', '✗', '✓', '✓', '✓']),
            ('batch · scheduled', ['✗', '✗', 'batch', '✓', '✓']),
            ('MCP servers', ['own only', 'catalog · read', 'catalog', '+ add', 'any']),
            ('commons', ['public shelf', 'read', 'read · write', 'read · write', '+ moderate']),
            ('hal cluster · vaults', ['✗', '✗', 'cluster', '✓', '✓']),
            ('expires', ['30 days', 'contract', '—', '—', '—']),
            ('issue keys · edit roles', ['✗', '✗', '✗', '✗', '✓'])]
    for j, (k, vals) in enumerate(rows):
        y = 6 + j
        if j % 2:
            t.fill(2, y, COLS - 4, 1, mix(NAVY, PANEL, .6))
        t.put(4, y, k, FG)
        for i, v in enumerate(vals):
            c = OK if v.startswith('✓') else BAD if v == '✗' else WARN if v == 'ask' else TURQ
            if i == 0 and c == TURQ:
                c = ROLE['Guest']
            t.put(x0 + i * dx, y, v, c)
    t.put(4, 23, 'ask = pause for approval  ·  auto = no prompts, safety floor still asks  ·  sandbox = no network', FAINT)
    t.box(1, 25, COLS - 2, 11, BORDER, title='policy as code', rtitle='~/.hal/org/policy.toml')
    code = ['[role.intern]', 'models   = ["claude-haiku-5-5", "local:*"]', 'effort   = { max = "medium" }',
            'tools    = { bash = "ask", computer_use = "deny" }', 'budget   = { monthly_usd = 50, hard_stop = true }']
    for i, c in enumerate(code):
        t.put(4, 26 + i, c, TEAL if c.startswith('[') else FG)
    t.put(70, 26, '[role.guest]', TEAL); t.put(70, 27, 'billing = "byo"   # never org', FG)
    t.put(70, 28, 'backends = ["local", "own_key",', FG); t.put(70, 29, '            "claude_code_own"]', FG)
    t.put(70, 30, 'mode = "auto"     # own machine', FG); t.put(70, 31, 'expires_days = 30', FG)
    t.put(4, 33, 'e edit in $EDITOR   d diff vs last version   ⏎ apply to 18 members + 4 guests', FAINT)
    status(t, 39, [('◆ ', VIOLET_L), ('admin', FG), ('  ·  roles', DIM)], 'last change: Nov 29 by sanjay ')
    return t


@screen('15_admin_requests', 'Access requests inbox · usage, sessions & telemetry',
        ['Access requests', 'Session viewer', 'OpenTelemetry (API + SDK tracing)', 'Usage per member'])
def admin_requests(f=0):
    t = Term(COLS, R); header(t, model='admin console', who='sanjay', r='Admin')
    t.segs(2, 2, [('hal admin', WHITE, True), ('  ›  requests', DIM), ('  (3)', TURQ)])
    reqs = [('Anisha', 'Researcher', 'Opus for 7 days', '"long-context eval of 40-page papers"', '2m'),
            ('Sujan', 'Intern', 'top up $25', '"cap hit mid-benchmark"', '3h'),
            ('Rojina', 'Intern', 'bash without ask', '"running pytest repeatedly"', '1d')]
    for i, (n, r_, w, why, ago) in enumerate(reqs):
        y = 4 + i * 3
        if i == 0:
            t.fill(2, y, COLS - 4, 2, mix(NAVY, TURQ, .12))
        t.segs(3, y, [('❯ ' if i == 0 else '  ', TURQ, True), (n + ' ', WHITE, True)]); role(t, 5 + len(n) + 1 + 1, y, r_)
        t.put(36, y, w, TURQ, bold=True); t.rput(COLS - 3, y, ago, DIM)
        t.put(7, y + 1, why, DIM)
    t.segs(3, 13, [('a', NAVY, True, OK), (' approve   ', FG), ('A', NAVY, True, OK), (' approve with limits   ', FG), ('d', NAVY, True, BAD), (' deny   ', FG), ('c', NAVY, True, TURQ), (' comment', FG)])
    t.box(1, 15, 55, 19, BORDER, title='usage · this week')
    us = [('Bibek', 488, 600), ('Kiran', 302, 600), ('Anisha', 212, 400), ('Prakriti', 151, 400), ('Sanjay', 63, 1000), ('Sujan', 50, 50), ('Rojina', 18, 50)]
    for i, (n, s, c) in enumerate(us):
        y = 17 + i * 2
        t.put(4, y, f'{n:<9}', FG)
        meter(t, 14, y, 26, s / c, WARN if s / c >= 1 else TURQ)
        t.put(42, y, f'${s} / {c}', DIM)
    t.put(4, 32, 'commons saved the team 1.9M tokens (~$41)', OK)
    t.box(57, 15, 54, 19, BORDER, title='live sessions', rtitle='otel → grafana')
    ss = [('Bibek', 'summit · 3 sherpas', 'running', '12:04'), ('Anisha', 'carving devanagari.py', 'running', '01:12'),
          ('Rojina', 'waiting for permission', 'blocked', '00:40'), ('Prakriti', 'batch · 500 evals', 'queued', '—')]
    for i, (n, a, st, tm) in enumerate(ss):
        y = 17 + i * 2
        c = {'running': OK, 'blocked': WARN, 'queued': DIM}[st]
        t.segs(59, y, [('● ', c), (f'{n:<9}', WHITE), (a[:26], FG)]); t.rput(109, y, tm, DIM)
    t.put(59, 26, 'trace  anisha/ses_8f2', WHITE, bold=True)
    spans = [('messages.create', 0, 18, TURQ), ('tool: read', 18, 3, CYAN), ('tool: edit', 21, 5, CYAN), ('messages.create', 26, 14, TURQ)]
    for i, (nm, s0, w, c) in enumerate(spans):
        t.put(59, 27 + i, f'{nm:<16}', DIM); t.put(76 + s0 // 2, 27 + i, '█' * max(1, w // 2), c)
    t.put(59, 32, 'SDK + API spans · tool uses · costs', FAINT)
    status(t, 39, [('◆ ', VIOLET_L), ('admin', FG), ('  ·  3 requests', TURQ)], 'otel export on ')
    return t


@screen('16_member_limits', 'Member side — role limit, budget cap, revoked or suspended key',
        ['Permission denied by role', 'Request access flow', 'Budget hard stop', 'Key revoked/suspended'])
def member_limits(f=0):
    t = Term(COLS, R); header(t, model='claude-haiku-5-5', who='sujan', r='Intern')
    user(t, 2, 'run the full benchmark with opus and push results to main')
    stage(t, 4, 14, 'denied', '◆ role limit', [('Needs admin approval', WARN, True)],
          [[('Interns can use ', FG), ('haiku · local', TURQ), (' — opus needs an admin.', FG)],
           [('Pushing to ', FG), ('main', TURQ), (' is outside your MCP scope (github: read).', FG)], '',
           [('r', NAVY, True, TURQ), (' request access   ', FG), ('h', NAVY, True, TURQ), (' run with haiku instead   ', FG), ('esc', NAVY, True, TURQ), (' cancel', FG)],
           '', [('request → ', DIM), ('Sanjay (Admin)', VIOLET_L), (' · usually answers within 1h', DIM)]], f, rt='policy: intern', col=WARN, tfg=WARN)
    toast(t, 2, 20, COLS - 4, 'warn', 'Budget at 80%  ·  $40 of $50 this month', 'HAL will stop at $50. Local models keep working for free.')
    toast(t, 2, 23, COLS - 4, 'bad', 'Monthly cap reached  ·  Claude calls paused', 'Switched to himalaya-gemma4-4b-it (local). Press r to request a top-up.')
    toast(t, 2, 26, COLS - 4, 'bad', 'Your key was suspended by an admin', 'Reason: "unusual usage — please talk to Sanjay". Local models and Commons still work.')
    toast(t, 2, 29, COLS - 4, 'info', 'Request approved  ·  opus for 7 days', 'Sanjay approved with a $25 cap. Retry the last message? ⏎')
    prompt(t, 33)
    status(t, 39, [('◆ ', TURQ), ('intern', FG), ('  ·  haiku', DIM)], '$50 / $50  cap reached ')
    return t


# ============================================================ COMMONS (shared knowledge)
@screen('17_commons_hit', 'Commons hit — reuse a teammate\'s finding instead of spending tokens',
        ['Commons lookup (shared DB)', 'Semantic match', 'Tokens saved', 'Freshness check'])
def commons_hit(f=0):
    t = Term(COLS, R); header(t, model=SON)
    user(t, 2, 'how does the Belebele npi split compare to FLORES-200 in script coverage?')
    stage(t, 4, 13, 'commons', '◆ commons', [('Checking the village notebook', TURQ, True)],
          [[('searching ', DIM), ('HAL Commons', WHITE), (' · 1,284 findings · pgvector', DIM)],
           [('match ', DIM), ('0.94', OK, True), ('  "Belebele vs FLORES-200 script coverage (npi)"', FG)],
           [('by    ', DIM), ('Prakriti', WHITE), ('  ·  2 days ago  ·  verified by 2 teammates', DIM)],
           [('fresh ', DIM), ('✓ ', OK), ('same dataset hashes · repo unchanged since', DIM)]], f, rt='0.4 s · 0 tokens')
    t.box(1, 18, COLS - 2, 14, TURQ, title='◆ found in Commons', tfg=TURQ, rtitle='saves ~41k tokens · ~$0.09')
    lines = ['Belebele npi uses 900 passages; 99.2% Devanagari, 0.8% Latin (numerals, names).',
             'FLORES-200 npi_Deva devtest: 1,012 sentences; 98.6% Devanagari, more Latin loanwords.',
             'The danda appears in 97% of Belebele lines vs 88% in FLORES — affects pre-tokenisation.']
    for i, l in enumerate(lines):
        t.segs(4, 20 + i, [('• ', TURQ), (l, FG)])
    t.segs(4, 24, [('sources  ', DIM), ('results/coverage.json', TURQ), ('  ·  ', FAINT), ('notebooks/script_stats.ipynb', TURQ), ('  ·  ', FAINT), ('commit 9e1c2a4', DIM)])
    opts(t, 4, 26, ['Use this finding  (0 tokens)', 'Use it and dig deeper on the danda', 'Ignore and recompute from scratch'], 0, 70)
    prompt(t, 33)
    status(t, 39, [('◆ ', TURQ), ('commons hit', OK), ('  ·  0 tokens used', DIM)], 'team saved 1.9M tokens this month ')
    return t


@screen('18_commons_save', 'Share a finding to Commons — title, tags, visibility, freshness',
        ['Save finding to shared DB', 'Visibility by role', 'Provenance (commit, files, session)', 'Staleness TTL'])
def commons_save(f=0):
    t = Term(COLS, R); header(t, model=SON)
    t.segs(2, 2, [('✓ ', OK), ('▲ ', TURQ), ('summit', WHITE, True), ('  benchmark both tokenizers · 3m 12s · 48.3k tokens', DIM)])
    t.box(1, 4, COLS - 2, 29, TURQ, title='◆ share to Commons?', tfg=TURQ, rtitle='so nobody pays for this twice')
    Y.draw(t, 4, 6, 'commons', f)
    kv(t, 40, 6, 'title', 'Devanagari pre-tokenizer vs BPE on FLORES-200 (npi)', vfg=WHITE)
    kv(t, 40, 7, 'summary', 'fertility 2.41 → 1.87 · 4% slower · regex compile fix', vfg=FG)
    t.put(40, 9, 'tags', DIM)
    x = 52
    for tg in ['tokenizer', 'npi', 'flores-200', 'benchmark']:
        x = badge(t, x, 9, tg, NAVY, mix(TURQ, WHITE, .2)) + 1
    t.put(40, 11, 'visibility', DIM)
    vis = [('everyone at HAL', True), ('Researchers + Engineers', False), ('only me', False)]
    for i, (v, on) in enumerate(vis):
        t.segs(52, 11 + i, [('◉ ' if on else '○ ', TURQ if on else DIM), (v, FG)])
    kv(t, 40, 15, 'stays fresh', 'until data/ or src/tokenizer changes', note='then marked stale')
    t.put(40, 17, 'provenance', DIM)
    for i, p in enumerate(['commit 4b7d9e1 · branch feat/deva-pretok', 'results/bench.json · src/tokenizer/devanagari.py',
                           'session ses_8f2 · claude-sonnet-5-5 · effort high', 'reviewed: not yet — teammates can verify']):
        t.segs(52, 17 + i, [('◆ ', FAINT), (p, FG)])
    t.put(40, 22, 'stored as', DIM); t.put(52, 22, 'Postgres + pgvector  ·  hal-commons.internal', TEAL)
    t.put(52, 23, 'embeddings computed locally (bge-m3) · no tokens billed', FAINT)
    opts(t, 40, 25, ['Share', 'Share and ask Bibek to verify', 'Not now'], 0, 60)
    t.put(40, 29, 'Auto-share policy: off  ·  /commons auto on to share every summit', FAINT)
    prompt(t, 34)
    status(t, 39, [('◆ ', TURQ), ('ask mode', FG), ('  ·  idle', DIM)], 'ctx ▰▰▰▰▱▱▱▱▱▱ 38% ')
    return t


@screen('19_commons_browse', '/commons — browse, search, stale findings, team feed',
        ['Commons browser', 'Stale/conflicting findings', 'Team activity feed', 'Token savings'])
def commons_browse(f=0):
    t = Term(COLS, R); header(t, model=SON)
    t.segs(2, 2, [('/commons', WHITE, True), ('  ', DIM)])
    t.fill(13, 2, 60, 1, PANEL); t.put(14, 2, '⌕ tokenizer npi', FG, PANEL)
    t.segs(76, 2, [('1,284 findings  ·  ', DIM), ('1.9M tokens saved', OK)])
    rows = [[('Devanagari pre-tokenizer vs BPE (npi)', WHITE, True), ('Anisha', FG), ('fresh', OK), ('12', TURQ), ('41k', DIM), ('2h', DIM)],
            [('Belebele vs FLORES script coverage', FG), ('Prakriti', FG), ('fresh', OK), ('9', TURQ), ('41k', DIM), ('2d', DIM)],
            [('NFC vs NFKC on HimalayaGPT corpus', FG), ('Bibek', FG), ('stale', WARN), ('7', TURQ), ('88k', DIM), ('9d', DIM)],
            [('Matra handling in sentencepiece', FG), ('Kiran', FG), ('conflict', BAD), ('3', TURQ), ('22k', DIM), ('12d', DIM)],
            [('Why gemma4 tokenizer splits ksha', FG), ('Rojina', FG), ('fresh', OK), ('5', TURQ), ('9k', DIM), ('3w', DIM)],
            [('Unicode TR29 notes for Devanagari', FG), ('Anisha', FG), ('fresh', OK), ('21', TURQ), ('14k', DIM), ('1mo', DIM)]]
    table(t, 3, 4, [('finding', 38, 'l'), ('by', 9, 'l'), ('state', 8, 'l'), ('reuses', 6, 'r'), ('worth', 6, 'r'), ('age', 4, 'r')], rows)
    t.fill(2, 6, 84, 1, mix(NAVY, TURQ, .14)); t.put(2, 6, '❯', TURQ, bold=True)
    t.box(1, 13, 72, 20, BORDER, title='NFC vs NFKC on HimalayaGPT corpus', rtitle='stale')
    toast(t, 3, 15, 68, 'warn', 'May be out of date', 'src/data/normalize.py changed in 3 commits since this was saved')
    t.put(4, 18, 'Normalising with NFKC folds compatibility forms and changed 0.4% of', FG)
    t.put(4, 19, 'tokens; NFC is safer for Devanagari and matches the training data.', FG)
    t.put(4, 21, 'Re-verify only what changed', WHITE, bold=True)
    t.put(4, 22, 'HAL will diff the 3 commits and re-run 1 of 4 checks (~6k tokens', DIM)
    t.put(4, 23, 'instead of 88k).', DIM)
    opts(t, 4, 25, ['Re-verify changed parts', 'Use as is (mark "used while stale")', 'Archive this finding'], 0, 66)
    t.put(4, 29, 'conflict view: Kiran and Bibek disagree on matra handling — both shown', FAINT)
    t.put(4, 30, 'with sources; a Researcher+ can mark one as accepted.', FAINT)
    t.box(75, 13, 36, 20, BORDER, title='team feed')
    feed = [('Anisha', 'shared', 'Devanagari pretok'), ('Bibek', 'verified', 'script coverage'), ('Prakriti', 'reused', 'TR29 notes'),
            ('Kiran', 'flagged', 'matra handling'), ('Rojina', 'asked', 'ksha split'), ('HAL', 'marked stale', 'NFC vs NFKC')]
    for i, (n, v, w) in enumerate(feed):
        y = 15 + i * 2
        t.segs(77, y, [('◆ ', FAINT), (n + ' ', WHITE), (v, TURQ)]); t.put(79, y + 1, w, DIM)
    prompt(t, 34, 'search Commons or ask a question…')
    status(t, 39, [('◆ ', TURQ), ('commons', FG), ('  ·  hal-commons.internal', DIM)], 'synced 10s ago ')
    return t


# ============================================================ CLAUDE CODE BRIDGE
@screen('20_claude_bridge', '/claude — HAL drives the Claude Code CLI and mirrors its session',
        ['Claude Code CLI bridge', 'Live mirror of Claude Code output', 'Relayed permission prompts'])
def claude_bridge(f=0):
    t = Term(COLS, R); header(t, model=SON + ' + claude code')
    user(t, 2, '/claude refactor the eval harness into a package and add type hints')
    stage(t, 4, 13, 'rope', '◆ claude bridge', [('Roping in Claude Code  ', TURQ, True), ('claude v2.4 · pid 48211', DIM)],
          [[('HAL wrote the brief: ', DIM), ('scope, files, tests to keep green', FG)],
           [('started  ', DIM), ('claude -p "<brief>" --output-format stream-json', TEAL)],
           [('mirror   ', DIM), ('every message, tool call and diff appears below', FG)],
           [('budget   ', DIM), ('your managed key · session cap $15', FG)]], f, rt='ctrl+\\ detach · esc stop')
    t.box(1, 18, COLS - 2, 15, hx('#3B5683'), title='claude code ▸ live', tfg=FG, rtitle='12 events')
    ev = [('●', FG, 'Reading eval/harness.py, eval/metrics.py, eval/run.py'),
          ('●', FG, 'Plan: move to hal_eval/ with __init__, keep CLI entry point'),
          ('✓', OK, 'Bash  mkdir -p hal_eval && git mv eval/*.py hal_eval/'),
          ('✓', OK, 'Edit  hal_eval/metrics.py  +41 −18  (type hints)'),
          ('◐', TURQ, 'Edit  hal_eval/harness.py  …')]
    for i, (m, c, s) in enumerate(ev):
        t.segs(4, 20 + i, [(m + ' ', c), (s, FG if m != '◐' else WHITE)])
    t.fill(3, 26, COLS - 6, 5, mix(NAVY, TURQ, .10))
    t.segs(4, 26, [('◆ relayed from Claude Code', TURQ, True)])
    t.put(4, 27, 'Claude Code wants to run:  pytest hal_eval -q', WHITE, bold=True)
    t.segs(4, 29, [('1', NAVY, True, TURQ), (' yes   ', FG), ('2', NAVY, True, TURQ), (' yes, don\'t ask again for pytest   ', FG), ('3', NAVY, True, TURQ), (' no, tell Claude…', FG)])
    t.put(4, 30, 'your answer is sent back to the Claude Code process', FAINT)
    prompt(t, 33, 'message Claude Code through HAL…')
    status(t, 39, [('◆ ', TURQ), ('bridge', FG), ('  ·  claude code running', OK)], '00:48 · $0.31 ')
    return t


@screen('21_claude_bridge_states', 'Claude bridge states — not installed, sign-in, finished, summary to Commons',
        ['Claude Code not installed', 'Claude Code sign-in', 'Bridge finished + handback', 'Detach/attach'])
def claude_states(f=0):
    t = Term(COLS, R); header(t, model=SON)
    t.box(1, 2, 55, 14, BORDER, title='claude not found')
    t.put(4, 4, 'HAL can\'t find the claude CLI on PATH.', FG)
    opts(t, 4, 6, ['Install  (npm i -g @anthropic-ai/claude-code)', 'Point HAL to a custom path', 'Do it with HAL\'s own agent instead'], 0, 50)
    t.put(4, 10, 'Interns: bridge disabled by policy', FAINT)
    t.box(57, 2, 54, 14, BORDER, title='claude needs sign-in')
    t.put(60, 4, 'Use your HAL-issued key for Claude Code?', FG)
    opts(t, 60, 6, ['Yes — pass managed key via env (recommended)', 'Use my own Claude login', 'Cancel'], 0, 48)
    t.put(60, 10, 'Spend counts toward your HAL budget.', FAINT)
    t.box(1, 17, COLS - 2, 16, TURQ, title='◆ Claude Code finished', tfg=TURQ, rtitle='4m 41s · $0.92')
    Y.draw(t, 4, 18, 'summit', f)
    t.put(40, 19, 'Back with HAL. Here\'s what Claude Code did:', WHITE, bold=True)
    for i, s in enumerate(['moved eval/ → hal_eval/ (package, __init__, py.typed)', 'added type hints to 14 functions; mypy --strict passes',
                           'kept `python -m hal_eval` working; 41 tests pass']):
        t.segs(40, 21 + i, [('✓ ', OK), (s, FG)])
    t.segs(40, 25, [('files  ', DIM), ('+212 −167 across 9 files', FG), ('   log ', DIM), ('cc_48211.jsonl', TURQ)])
    opts(t, 40, 27, ['Review the diff in HAL', 'Share summary to Commons', 'Ask Claude Code a follow-up'], 0, 66)
    prompt(t, 34)
    status(t, 39, [('◆ ', TURQ), ('bridge', FG), ('  ·  finished', OK)], 'detached sessions: 0 ')
    return t


# ============================================================ MCP
@screen('22_mcp_manager', '/mcp — servers, org catalog, tunnels, auth & failures',
        ['MCP connector (remote)', 'Local stdio MCP (client-side helpers)', 'MCP tunnels (private network)', 'Org MCP catalog (admin)', 'MCP auth'])
def mcp_manager(f=0):
    t = Term(COLS, R); header(t, model=SON)
    t.segs(2, 2, [('/mcp', WHITE, True), ('  servers for this session', DIM)])
    rows = [[('github', WHITE, True), ('remote', DIM), ('connected', OK), ('38', FG), ('org catalog', DIM), ('read · write PRs', FG)],
            [('huggingface-hub', WHITE, True), ('remote', DIM), ('connected', OK), ('12', FG), ('org catalog', DIM), ('read', FG)],
            [('hal-cluster', WHITE, True), ('tunnel', DIM), ('connected', OK), ('9', FG), ('private · no inbound ports', DIM), ('jobs · gpus', FG)],
            [('hal-commons', WHITE, True), ('tunnel', DIM), ('connected', OK), ('6', FG), ('private', DIM), ('findings', FG)],
            [('notion', WHITE, True), ('remote', DIM), ('needs sign-in', WARN), ('—', DIM), ('org catalog', DIM), ('', FG)],
            [('label-studio', WHITE, True), ('stdio', DIM), ('failed', BAD), ('—', DIM), ('local · ~/.hal/mcp.json', DIM), ('', FG)],
            [('slack', FAINT), ('remote', FAINT), ('blocked', FAINT), ('—', FAINT), ('not allowed for Researcher', FAINT), ('', FG)]]
    table(t, 3, 4, [('server', 16, 'l'), ('type', 7, 'l'), ('status', 13, 'l'), ('tools', 5, 'r'), ('source', 27, 'l'), ('scope', 18, 'l')], rows)
    t.fill(2, 10, COLS - 4, 1, mix(NAVY, TURQ, .14)); t.put(2, 10, '❯', TURQ, bold=True)
    t.box(1, 14, 55, 19, WARN, title='notion · sign in', tfg=WARN)
    t.put(4, 16, 'Open this link to connect Notion:', FG)
    t.put(4, 17, 'https://mcp.notion.com/authorize?c=hal…', TURQ)
    t.put(4, 18, 'or scan the code on your phone', DIM)
    import random
    rnd = random.Random(3)
    for yy in range(20, 29):
        for xx in range(4, 22):
            if rnd.random() < .5:
                t.put(xx, yy, '█', FG)
    t.put(24, 22, 'waiting for browser…', DIM)
    t.put(24, 23, 'times out in 4:51', FAINT)
    t.box(57, 14, 54, 19, BAD, title='label-studio · failed', tfg=BAD)
    t.put(60, 16, 'stdio server exited (code 127)', FG)
    t.fill(60, 18, 48, 2, PANEL)
    t.put(61, 18, '$ npx label-studio-mcp', DIM, PANEL); t.put(61, 19, 'sh: npx: command not found', BAD, PANEL)
    opts(t, 60, 21, ['Retry', 'Edit ~/.hal/mcp.json', 'Disable for this session'], 0, 46)
    t.put(60, 25, 'add server', WHITE, bold=True)
    t.put(60, 26, '/mcp add <url>          remote (Engineer+)', DIM)
    t.put(60, 27, '/mcp add --stdio <cmd>  local process', DIM)
    t.put(60, 28, '/mcp catalog            org-approved list', DIM)
    t.put(60, 30, 'admins publish the catalog in hal admin › mcp', FAINT)
    prompt(t, 34)
    status(t, 39, [('◆ ', TURQ), ('mcp', FG), ('  ·  4 connected · 1 auth · 1 failed', DIM)], '65 tools · tool search on ')
    return t


@screen('23_tools_parallel', 'Tool calls — MCP, parallel, tool search, programmatic, structured output',
        ['MCP tool call', 'Parallel tool use', 'Tool search tool', 'Programmatic tool calling', 'Code execution tool',
         'Structured outputs', 'Strict tool use', 'Forced tool use', 'Custom tools', 'Fine-grained tool streaming'])
def tools(f=0):
    t = Term(COLS, R); header(t, model=SON)
    user(t, 2, 'find open PRs touching the tokenizer, check CI, and give me a JSON status report')
    t.segs(2, 4, [('⌕ ', TURQ), ('tool search', WHITE, True), ('  65 tools → loaded 4: ', DIM), ('github.list_prs  github.get_checks  hf.model_info  commons.search', TEAL)])
    t.segs(2, 6, [('⇉ ', TURQ), ('parallel', WHITE, True), ('  3 calls at once', DIM)])
    tool(t, 7, '◇', 'github', 'list_prs(repo="HimalayaAI/tokenizer", state="open")', '4 PRs · 0.6s', x=4)
    tool(t, 8, '◇', 'commons', 'search("tokenizer CI flaky")', '1 finding · 0.2s', x=4)
    tool(t, 9, '◇', 'hf', 'model_info("himalaya-ai/himalaya-gemma4")', '0.4s', x=4)
    t.segs(2, 11, [('▣ ', TURQ), ('code', WHITE, True), ('  calling tools from a script in the sandbox — 1 round trip instead of 4', DIM)])
    t.fill(4, 12, 74, 5, PANEL)
    code = ['for pr in prs:', '    checks = github.get_checks(pr.number)', '    status[pr.number] = summarize(checks)', 'print(json.dumps(status))']
    for i, c in enumerate(code):
        t.put(5, 12 + i, c, FG, PANEL)
    t.put(80, 12, 'sandbox', DIM); t.put(80, 13, 'python 3.12 · no net', FAINT)
    t.put(80, 14, '4 tool calls', DIM); t.put(80, 15, '1.9 s', DIM)
    t.box(1, 18, 70, 15, BORDER, title='structured output', rtitle='schema ✓ valid')
    js = ['{', '  "open_prs": 4,', '  "failing": [{"pr": 212, "check": "unit-npi", "flaky": true}],',
          '  "ready_to_merge": [207, 215],', '  "blocked": [{"pr": 219, "reason": "needs review"}],', '  "commons_hint": "unit-npi flaky on matras — see finding #881"', '}']
    for i, j in enumerate(js):
        t.put(4, 20 + i, j, TEAL if '"' in j else FG)
    t.put(4, 28, 'schema: ~/.hal/schemas/pr_status.json  ·  strict', DIM)
    t.put(4, 29, 'export  o write file   c copy   p pipe to jq', FAINT)
    t.box(72, 18, 39, 15, BORDER, title='custom tool streaming')
    t.put(74, 20, 'hal_cluster.submit_job(', FG)
    t.put(74, 21, '  gpus=2, image="hal/train:1.4",', FG)
    t.put(74, 22, '  cmd="python train.py --cfg ', FG)
    t.put(74, 23, '       configs/deva_' + ('█' if f % 2 else ''), FG)
    t.put(74, 25, 'arguments stream as Claude writes', FAINT)
    t.put(74, 26, 'them — you can stop early.', FAINT)
    t.segs(74, 28, [('forced ', DIM), ('→ always call', FG)])
    t.put(74, 29, 'report_status at the end', FG)
    prompt(t, 34)
    status(t, 39, [('◆ ', TURQ), ('ask mode', FG), ('  ·  4 tools loaded of 65', DIM)], 'ctx ▰▰▱▱▱▱▱▱▱▱ 16% ')
    return t


# ============================================================ CONTEXT, CACHE, BUDGETS
@screen('24_context_cache', '/context — usage, prompt cache, diagnostics, compaction, context editing',
        ['Prompt caching', '5-minute / 1-hour cache', 'Automatic caching', 'Explicit cache breakpoints', 'Cache diagnostics',
         'Threshold compaction', 'On-demand compaction', 'Keep-tail compaction', 'Background compaction', 'Context editing',
         'Mid-conversation system messages', 'Mid-conversation tool changes', 'Turn-scoped system messages', 'Message threads'])
def context(f=0):
    t = Term(COLS, R); header(t, model=SON)
    t.segs(2, 2, [('/context', WHITE, True), ('  141k / 200k tokens', DIM)])
    segs = [('system', 4, VIOLET_L), ('tools', 6, BLUE_L), ('commons', 5, TEAL), ('files', 22, CYAN), ('history', 30, TURQ), ('thinking', 3, LEAF_L)]
    x = 2
    for nm, w, c in segs:
        t.put(x, 4, '█' * w, c); x += w
    t.put(x, 4, '░' * (100 - x + 2), FAINT)
    x = 2
    for nm, w, c in segs:
        t.segs(x if x < 90 else 90, 5, [('■ ', c), (nm, DIM)]); x += max(w, len(nm) + 3)
    t.box(1, 7, 55, 13, BORDER, title='prompt cache')
    t.segs(4, 9, [('hit rate  ', DIM), ('91%', OK, True), ('  last 20 turns', DIM)])
    meter(t, 4, 10, 48, .91, OK)
    kv(t, 4, 12, 'mode', 'automatic', note='moves with chat')
    kv(t, 4, 13, 'lifetime', '5 min', note='1 h: Engineer+')
    kv(t, 4, 14, 'pinned', 'system + tools + commons', note='explicit')
    toast(t, 3, 16, 51, 'warn', 'Last turn missed the cache', 'tools list changed at block 2 → see diagnostics')
    t.box(57, 7, 54, 13, BORDER, title='cache diagnostics')
    t.put(60, 9, 'prefix compared with previous request', DIM)
    for i, (blk, st, c) in enumerate([('system prompt', 'same', OK), ('tools (65)', 'changed: +notion.search', BAD), ('commons pins', 'not reached', DIM), ('history', 'not reached', DIM)]):
        t.segs(60, 11 + i, [(f'{blk:<15}', FG), (st, c)])
    t.put(60, 16, 'fix: offer notion mid-conversation instead of', FAINT)
    t.put(60, 17, 'editing the tools array → prefix stays cached', FAINT)
    t.box(1, 21, 55, 12, BORDER, title='compaction')
    opts(t, 4, 23, ['Compact now, keep last 6 turns word for word', 'Compact in background, keep working', 'Summarise everything', 'Auto at 85% (on)'], 0, 50)
    t.put(4, 28, 'Packing the rucksack:', TURQ)
    t.put(4, 29, 'saves ~96k tokens', DIM)
    t.put(4, 30, 'kept-turn thinking stays valid', DIM)
    Y.mini(t, 44, 27)
    t.box(57, 21, 54, 12, BORDER, title='context editing · system notes')
    t.segs(60, 23, [('✓ ', OK), ('clear old tool results  ', FG), ('(-31k, 14 results)', DIM)])
    t.segs(60, 24, [('✓ ', OK), ('clear old thinking blocks  ', FG), ('(-6k)', DIM)])
    t.segs(60, 26, [('◆ ', VIOLET_L), ('mid-conversation note', FG)])
    t.put(62, 27, '"Now in review mode: don\'t edit files."', DIM)
    t.segs(62, 28, [('scope  ', DIM), ('until next message', TURQ), ('  · 0 tokens after', FAINT)])
    t.segs(60, 30, [('threads ', DIM), ('only new messages sent each turn', FG)])
    prompt(t, 34)
    status(t, 39, [('◆ ', TURQ), ('ask mode', FG), ('  ·  ctx 71%', WARN)], 'cache 91% · auto-compact at 85% ')
    return t


@screen('25_budgets', 'Session $ budget, task token budget, warnings and hard stops',
        ['Session budgets', 'Task budgets', 'Budget warning', 'Budget hard stop'])
def budgets(f=0):
    t = Term(COLS, R); header(t, model=SON)
    user(t, 2, '/budget')
    t.box(1, 4, 55, 16, BORDER, title='session budget', rtitle='set by you · capped by admin')
    t.segs(4, 6, [('$11.40', WHITE, True), (' of $15.00', DIM)]); meter(t, 4, 7, 48, 11.4 / 15, WARN)
    t.put(4, 9, 'per-model spend', DIM)
    for i, (m, v, p) in enumerate([('sonnet-5-5', '$9.80', .65), ('haiku-5-5', '$0.40', .03), ('claude code bridge', '$1.20', .08), ('local', '$0.00', 0)]):
        t.put(4, 10 + i, f'{m:<20}', FG); meter(t, 25, 10 + i, 18, p); t.put(45, 10 + i, v, DIM)
    t.put(4, 15, 'monthly: $212 of $400 (Researcher cap)', DIM)
    t.put(4, 17, 'b change   l downgrade at 90%', FAINT)
    t.box(57, 4, 54, 16, BORDER, title='task budget', rtitle='tokens for this agentic loop')
    t.segs(60, 6, [('84k', WHITE, True), (' of 120k tokens', DIM)]); meter(t, 60, 7, 47, .7)
    t.put(60, 9, 'HAL tells Claude how much room it has, so', FG)
    t.put(60, 10, 'it plans to finish before running out.', FG)
    blocks(t, 60, 12, 5, 3); t.put(67, 12, '3/5 plan steps done', DIM)
    t.put(60, 14, 'estimated to finish at ~108k', OK)
    toast(t, 2, 21, COLS - 4, 'warn', 'Session at 76% of $15', 'Remaining steps: tests + benchmark (≈ $2.10). Continue?')
    toast(t, 2, 24, COLS - 4, 'bad', 'Session budget reached  ·  stopped safely', 'Work so far is saved. Finish locally for free, raise the budget, or ask an admin.')
    opts(t, 4, 27, ['Finish on himalaya-gemma4 (local, free)', 'Raise session budget to $20  (within your cap)', 'Stop here and summarise'], 0, 70)
    prompt(t, 33)
    status(t, 39, [('◆ ', TURQ), ('ask mode', FG)], '$11.40 / $15  ·  84k / 120k tok ')
    return t


@screen('26_refusals_errors', 'Refusals, fallback, streaming refusal, API errors & retries',
        ['Classifier refusals', 'Server-side fallback', 'Client-side fallback', 'Fallback credit', 'Streaming refusals', 'Error / retry'])
def refusals(f=0):
    t = Term(COLS, R); header(t, model=SON)
    stage(t, 2, 14, 'whiteout', '◆ whiteout', [('Whiteout  ', WARN, True), ('HAL hit a snag and is regrouping', DIM)],
          [[('529 overloaded ', BAD), ('from api.anthropic.com', DIM)], [('retry 2 of 4 in ', DIM), ('3s', WHITE, True), ('  (exponential backoff)', FAINT)], '',
           [('r', NAVY, True, TURQ), (' retry now   ', FG), ('l', NAVY, True, TURQ), (' continue on local   ', FG), ('esc', NAVY, True, TURQ), (' stop', FG)]], f, rt='', col=WARN, tfg=WARN)
    toast(t, 2, 17, COLS - 4, 'info', 'Declined by a safety classifier  ·  handled as a normal reply', 'HAL showed the reply as is. Rephrase, or retry on a fallback model below.')
    toast(t, 2, 20, COLS - 4, 'hal', 'Retried on claude-sonnet-5-5 automatically  ·  server-side fallback', 'One response returned. Billed as if it ran there from the start (fallback credit).')
    toast(t, 2, 23, COLS - 4, 'warn', 'Stream stopped  ·  stop_reason: refusal', 'Partial text kept above the line. Nothing was written to files.')
    toast(t, 2, 26, COLS - 4, 'bad', 'Network lost', 'Your message is queued and will send when you reconnect. Local model still available.')
    t.put(2, 29, 'fallback order (client-side, from policy):  claude-sonnet-5-5 → claude-haiku-5-5 → local', DIM)
    t.put(2, 30, 'HAL never retries a refusal silently on a weaker model without telling you.', FAINT)
    prompt(t, 33)
    status(t, 39, [('◆ ', TURQ), ('retrying', WARN)], 'attempt 2/4 ')
    return t


# ============================================================ BATCH, SCHEDULE, WEBHOOKS
@screen('27_batch_schedule', 'Batch jobs, background jobs, scheduled runs, webhooks',
        ['Batch processing', 'Background jobs (/chiya)', 'Scheduled deployments', 'Webhooks'])
def batch(f=0):
    t = Term(COLS, R); header(t, model=SON)
    user(t, 2, '/batch run eval/prompts_npi.jsonl on haiku and sonnet')
    stage(t, 4, 13, 'caravan', '◆ batch', [('Leading the yak caravan  ', TURQ, True), ('1,000 requests · half price', DIM)],
          [[('haiku   ', DIM)], [('sonnet  ', DIM)], '', [('est. ', DIM), ('$3.80', TURQ), (' vs $7.60 live  ·  usually < 1 h', DIM)],
           [('you can close HAL — results land in ', DIM), ('results/batch_17/', TURQ)]], f, rt='msgbatch_01H…')
    meter(t, 48, 7, 40, .82); t.put(90, 7, '410 / 500', DIM)
    meter(t, 48, 8, 40, .46); t.put(90, 8, '231 / 500', DIM)
    t.box(1, 18, 55, 15, BORDER, title='/chiya  background jobs')
    jobs = [('watch', 'pytest -q --looponfail', 'running', '14m'), ('train', 'hal-cluster job 8812 (2×A100)', 'running', '2h'),
            ('index', 'commons re-embed', 'done', '—'), ('serve', 'llama.cpp server :8080', 'running', '1d')]
    for i, (n, c, st, tm) in enumerate(jobs):
        y = 20 + i * 2
        t.segs(4, y, [('● ' if st == 'running' else '✓ ', OK if st == 'done' else TURQ), (f'{n:<6}', WHITE, True), (c[:34], FG)]); t.rput(53, y, tm, DIM)
    t.put(4, 29, 'j attach   k stop   l logs', FAINT)
    t.box(57, 18, 54, 15, BORDER, title='scheduled · webhooks', rtitle='Engineer+')
    sch = [('nightly-eval', '0 2 * * *', 'next 02:00'), ('weekly-commons-tidy', 'Sun 06:00', 'next Sun'), ('hf-release-check', 'every 6h', 'next 15:00')]
    for i, (n, c, nx) in enumerate(sch):
        t.segs(60, 20 + i, [('◷ ', TURQ), (f'{n:<20}', WHITE), (f'{c:<11}', DIM), (nx, FAINT)])
    t.put(60, 24, 'webhooks', DIM)
    for i, (ev, url) in enumerate([('session.completed', '→ slack #hal-runs'), ('budget.exceeded', '→ admin email'), ('batch.ended', '→ hal-cluster')]):
        t.segs(60, 25 + i, [('↗ ', TURQ), (f'{ev:<19}', FG), (url, DIM)])
    t.put(60, 29, 'n new schedule   w add webhook', FAINT)
    prompt(t, 34)
    status(t, 39, [('◆ ', TURQ), ('1 batch · 3 background jobs', FG)], 'ctx ▰▱▱▱▱▱▱▱▱▱ 9% ')
    return t


# ============================================================ COMPUTER / BROWSER
@screen('28_computer_browser', 'Browser & computer use — live pixel preview, actions, confirmations',
        ['Browser use tool', 'Computer use tool', 'Browser/computer use SDK toolsets', 'Sensitive-action confirmation'])
def computer(f=0):
    t = Term(COLS, R); header(t, model=SON)
    user(t, 2, 'open the HF dataset page for flores-200 npi and download the devtest split')
    t.box(1, 4, 60, 22, BORDER, title='browser · headless chromium', rtitle='1280×800')
    # pixel 'screenshot' (half-block)
    from sprites import Canvas, PAL
    c = Canvas(56, 38)
    for y in range(38):
        for x in range(56):
            c.px[y][x] = hx('#F5F7FA')
    for x in range(56):
        for y in range(4):
            c.px[y][x] = hx('#E3E8EF')
    for x in range(3, 30):
        c.px[1][x] = c.px[2][x] = hx('#FFFFFF')
    for y in range(7, 10):
        for x in range(4, 26):
            c.px[y][x] = hx('#1F2937')
    for i in range(6):
        for x in range(4, 50 - (i * 5) % 17):
            c.px[13 + i * 3][x] = hx('#9AA5B4')
    for y in range(30, 34):
        for x in range(36, 52):
            c.px[y][x] = hx('#FF9D00') if True else 0
    for y in range(29, 35):   # cursor highlight
        c.px[y][35] = c.px[y][52] = TURQ
    for x in range(35, 53):
        c.px[29][x] = c.px[34][x] = TURQ
    c.blit(t, 3, 5)
    t.put(3, 25, 'huggingface.co/datasets/…/flores_200', DIM)
    t.box(62, 4, 49, 22, BORDER, title='actions')
    acts = [('✓', 'navigate', 'huggingface.co/datasets/…'), ('✓', 'screenshot', ''), ('✓', 'click', '"Files and versions"'),
            ('✓', 'scroll', 'down 3'), ('◐', 'click', '"devtest/npi_Deva.parquet ↓"')]
    for i, (m, a, d) in enumerate(acts):
        t.segs(64, 6 + i, [(m + ' ', OK if m == '✓' else TURQ), (f'{a:<11}', WHITE), (d[:30], DIM)])
    t.put(64, 12, 'computer use (desktop)', WHITE, bold=True)
    t.put(64, 13, 'off for your role · Engineer+ with ask', DIM)
    t.put(64, 15, 'runs in', DIM); t.put(72, 15, 'HAL sandbox VM (SDK toolset)', FG)
    t.put(64, 16, 'cookies', DIM); t.put(72, 16, 'fresh profile, no sign-ins', FG)
    t.fill(2, 27, COLS - 4, 5, mix(NAVY, TURQ, .10))
    t.segs(4, 27, [('◆ confirm', TURQ, True), ('  this action downloads a file', DIM)])
    t.put(4, 28, 'Download npi_Deva.parquet (2.1 MB) to data/flores200/ ?', WHITE, bold=True)
    t.segs(4, 30, [('1', NAVY, True, TURQ), (' yes   ', FG), ('2', NAVY, True, TURQ), (' yes for this site   ', FG), ('3', NAVY, True, TURQ), (' no', FG)])
    prompt(t, 33, 'take over: type a URL or instruction…')
    status(t, 39, [('◆ ', TURQ), ('browser', FG), ('  ·  step 5', DIM)], 'screenshots kept 10 min ')
    return t


# ============================================================ FILES, VISION, CITATIONS
@screen('29_files_citations', 'Files, PDFs, images — with citations to exact passages',
        ['Files API', 'PDF support', 'Vision (images)', 'Citations', 'Search results (custom sources)', 'Web search tool', 'Web fetch tool', 'Web domain restrictions'])
def files(f=0):
    t = Term(COLS, R); header(t, model=SON)
    user(t, 2, 'what does @papers/indic_tok.pdf say about conjuncts? compare with @figs/fertility.png')
    t.segs(2, 4, [('📎' if False else '▤ ', TURQ), ('indic_tok.pdf', WHITE), ('  41 pages · 2.3 MB · uploaded once → file_011…', DIM)])
    t.segs(2, 5, [('▧ ', TURQ), ('fertility.png', WHITE), ('  1600×900 · chart', DIM)])
    t.segs(2, 6, [('◎ ', TURQ), ('web search', WHITE), ('  allowed: arxiv.org, aclanthology.org, huggingface.co', DIM), ('  (admin list)', FAINT)])
    t.box(1, 8, 72, 24, BORDER, title='answer')
    ans = [('The paper treats conjuncts (e.g. क्ष) as single grapheme', '¹'), ('clusters and reports 18% fewer tokens per word than byte-BPE.', ''),
           ('', ''), ('Your chart shows a similar gap: 2.41 → 1.87 on FLORES npi', '²'), ('(−22%), slightly larger than the paper\'s Hindi result', '³'),
           ('because Nepali text in FLORES has more conjunct-heavy words.', '')]
    for i, (a, n) in enumerate(ans):
        if 'क्ष' in a:
            t.put(4, 10 + i, 'The paper treats conjuncts (e.g.     ) as single grapheme', FG)
            t.overlay(36, 10 + i, 'क्ष', TEAL, scale=1.05)
        else:
            t.put(4, 10 + i, a, FG)
        if n:
            t.put(4 + len(a) + 1, 10 + i, n, TURQ, bold=True)
    t.put(4, 17, 'citations', DIM)
    cites = [('¹', 'indic_tok.pdf p.7', '"…conjuncts are kept whole, reducing tokens per word by 18%…"'),
             ('²', 'fertility.png', 'bars: bpe 2.41 · deva 1.87'),
             ('³', 'aclanthology.org/2025.findings…', 'Table 3, Hindi row')]
    for i, (n, s, q) in enumerate(cites):
        t.segs(4, 18 + i * 2, [(n + ' ', TURQ, True), (s, WHITE)]); t.put(7, 19 + i * 2, q, DIM)
    t.put(4, 25, 'commons sources', DIM)
    t.segs(4, 26, [('⁴ ', TURQ, True), ('finding #881 by Kiran', WHITE), ('  cited like a search result', DIM)])
    t.put(4, 28, '⏎ on a citation opens the page at that passage', FAINT)
    t.box(74, 8, 37, 24, BORDER, title='indic_tok.pdf · p.7')
    for i in range(14):
        w = 31 - (i * 7) % 9
        t.put(76, 10 + i, '▬' * w if i not in (5, 6) else '', FAINT)
    t.fill(76, 15, 32, 2, mix(NAVY, TURQ, .25))
    t.put(76, 15, '…conjuncts are kept whole,', WHITE, mix(NAVY, TURQ, .25))
    t.put(76, 16, 'reducing tokens per word 18%', WHITE, mix(NAVY, TURQ, .25))
    t.put(76, 25, 'page preview · ←→ pages', FAINT)
    prompt(t, 33)
    status(t, 39, [('◆ ', TURQ), ('ask mode', FG), ('  ·  3 citations', DIM)], 'ctx ▰▰▰▱▱▱▱▱▱▱ 29% ')
    return t


# ============================================================ MEMORY, ADVISOR, OUTCOMES
@screen('30_memory_advisor', 'Memory, advisor consult, outcomes grading, multi-agent threads',
        ['Memory tool', 'Memory stores', 'Dreams (memory reorganisation)', 'Advisor tool', 'Outcomes (rubric grader)',
         'Multiagent orchestration', 'Session threads', 'Dynamic workflows'])
def memory_adv(f=0):
    t = Term(COLS, R); header(t, model='claude-haiku-5-5 → advisor opus')
    stage(t, 2, 14, 'lantern', '◆ advisor', [('Consulting the advisor  ', TURQ, True), ('haiku asks opus for a plan', DIM)],
          [[('executor  ', DIM), ('claude-haiku-5-5', FG), ('  stuck on a failing matra test', DIM)],
           [('advisor   ', DIM), ('claude-opus-5-5', VIOLET_L), ('  2 consults left this session', DIM)], '',
           [('advice: ', DIM), ('"The test assumes NFC; normalise inputs in the fixture,', FG)],
           [('         ', DIM), ('not in split(). Then re-run only test_matras."', FG)]], f, rt='+$0.04')
    t.box(1, 17, 55, 16, BORDER, title='memory', rtitle='~/.hal/memory · team store')
    mem = [('me/preferences.md', 'prefers pytest -q, NFC everywhere'), ('me/projects/tokenizer.md', 'branch feat/deva-pretok, open TODOs'),
           ('team/conventions.md', 'commit style, eval datasets, seeds'), ('team/gotchas.md', 'FLORES npi has 3 broken lines')]
    for i, (p, d) in enumerate(mem):
        t.segs(4, 19 + i * 2, [('▤ ', TURQ), (p, WHITE)]); t.put(6, 20 + i * 2, d, DIM)
    t.segs(4, 28, [('✎ ', VIOLET_L), ('HAL updated ', DIM), ('me/projects/tokenizer.md', TURQ)])
    t.segs(4, 30, [('◷ dreams ', TURQ), ('nightly: 6 notes → 2, 1 stale removed', DIM)])
    t.box(57, 17, 54, 16, BORDER, title='outcome · threads')
    t.segs(60, 19, [('target  ', DIM), ('"all npi tests pass, fertility ≤ 1.9"', FG)])
    rub = [('tests pass', '✓', OK), ('fertility ≤ 1.9 on FLORES', '✓  1.87', OK), ('no slowdown > 5%', '✗  6.1%', BAD), ('docs updated', '○', DIM)]
    for i, (r_, v, c) in enumerate(rub):
        t.segs(60, 20 + i, [(f'{r_:<28}', FG), (v, c)])
    t.put(60, 24, 'grader: separate model · attempt 2 of 5', FAINT)
    t.put(60, 26, 'threads', WHITE, bold=True)
    th = [('main', 'orchestrating', TURQ), ('s1 perf', 'profiling regex', TURQ), ('s2 docs', 'done', OK)]
    for i, (n, s, c) in enumerate(th):
        t.segs(60, 27 + i, [('● ', c), (f'{n:<9}', WHITE), (s, DIM)])
    t.put(60, 31, 'tab switch thread · i interrupt · a archive', FAINT)
    prompt(t, 34)
    status(t, 39, [('◆ ', TURQ), ('outcome 2/4 met', WARN)], 'advisor 1/3 used ')
    return t


# ============================================================ SKILLS, ADMIN SECURITY
@screen('31_skills', 'Skills — team skills, pre-built document skills, slash commands',
        ['Agent Skills', 'Custom Skills', 'Pre-built Agent Skills (pptx, xlsx, docx, pdf)', 'Text editor tool', 'Bash tool'])
def skills(f=0):
    t = Term(COLS, R); header(t, model=SON)
    user(t, 2, 'make a 5-slide deck of this week\'s tokenizer results for the Friday sync')
    t.segs(2, 4, [('✦ ', TURQ), ('skill', WHITE, True), ('  pptx  (pre-built)', FG), ('  loaded automatically — matches "deck"', DIM)])
    t.segs(2, 5, [('✦ ', TURQ), ('skill', WHITE, True), ('  hal-brand  (team)', FG), ('  colors, Poppins/Montserrat, logo rules', DIM)])
    tool(t, 7, '▤', 'commons', 'search("tokenizer results this week")', '3 findings')
    tool(t, 8, '▱', 'write', 'out/tokenizer_week48.pptx', '5 slides')
    t.box(1, 10, COLS - 2, 22, BORDER, title='/skills', rtitle='team · personal · pre-built')
    rows = [[('hal-brand', WHITE, True), ('team', TURQ), ('brand colors, fonts, logo usage', FG), ('Anisha', DIM)],
            [('hf-release', WHITE, True), ('team', TURQ), ('model card + upload checklist', FG), ('Bibek', DIM)],
            [('eval-suite', WHITE, True), ('team', TURQ), ('FLORES / Belebele / news evals', FG), ('Prakriti', DIM)],
            [('nepali-normalise', WHITE, True), ('team', TURQ), ('NFC, danda, numerals', FG), ('Kiran', DIM)],
            [('pptx · xlsx · docx · pdf', WHITE, True), ('pre-built', VIOLET_L), ('office documents', FG), ('Anthropic', DIM)],
            [('my-standup', WHITE, True), ('personal', LEAF_L), ('daily standup note from git log', FG), ('you', DIM)]]
    table(t, 4, 12, [('skill', 26, 'l'), ('scope', 10, 'l'), ('what it does', 36, 'l'), ('owner', 10, 'l')], rows)
    t.put(4, 21, 'new skill', WHITE, bold=True)
    t.put(4, 22, '/skills new     scaffold SKILL.md + scripts in ~/.hal/skills', DIM)
    t.put(4, 23, '/skills share   publish to the team (Researcher+)', DIM)
    t.put(4, 24, '/skills test    dry-run on a sample prompt', DIM)
    t.put(4, 26, 'Skills run with your role\'s tools: an Intern\'s skill can\'t use bash without ask.', FAINT)
    t.put(4, 27, 'Team skills live in hal-commons, versioned, with an owner who reviews changes.', FAINT)
    prompt(t, 33)
    status(t, 39, [('◆ ', TURQ), ('2 skills active', FG)], 'ctx ▰▰▱▱▱▱▱▱▱▱ 14% ')
    return t


@screen('32_admin_security', 'Admin › security — residency, retention, vaults, sandboxes, telemetry',
        ['Data residency (inference geo, workspace geo)', 'Enterprise Frontier Safeguards / ZDR', 'Vaults (credentials)',
         'Self-hosted sandboxes', 'Self-hosted Managed Agents', 'Permission policies', 'OpenTelemetry export', 'Linked billing', 'SDK middleware'])
def admin_sec(f=0):
    t = Term(COLS, R); header(t, model='admin console', who='sanjay', r='Admin')
    t.segs(2, 2, [('hal admin', WHITE, True), ('  ›  security & data', DIM)])
    t.box(1, 4, 55, 14, BORDER, title='data')
    kv(t, 4, 6, 'inference', 'ap-south (Mumbai)', kw=14)
    kv(t, 4, 7, 'storage', 'ap-south', kw=14, note='workspace')
    kv(t, 4, 8, 'retention', 'zero data retention', kw=14)
    kv(t, 4, 9, 'safety data', 'sealed → our s3 bucket', kw=14)
    kv(t, 4, 10, 'human review', 'ours, not Anthropic', kw=14)
    kv(t, 4, 12, 'commons db', 'pg16 · encrypted', kw=14)
    kv(t, 4, 13, 'local models', 'never leave the machine', kw=14)
    kv(t, 4, 15, 'billing', 'one org invoice', kw=14, note='per-member')
    t.box(57, 4, 54, 14, BORDER, title='vaults · credentials')
    vs = [('github-app', 'org', 'all roles (scoped)'), ('hf-write-token', 'org', 'Engineer+'), ('wandb', 'per-user', '6 members'), ('aws-hal-cluster', 'org', 'via tunnel only')]
    for i, (n, sc, who) in enumerate(vs):
        t.segs(60, 6 + i * 2, [('◈ ', TURQ), (f'{n:<17}', WHITE), (f'{sc:<9}', DIM), (who, FG)])
    t.put(60, 15, 'referenced by id; never shown to the model', FAINT)
    t.put(60, 16, 'or written into transcripts', FAINT)
    t.box(1, 19, 55, 14, BORDER, title='sandboxes & agents')
    kv(t, 4, 21, 'tool runs', 'self-hosted · hal-cluster', kw=14)
    kv(t, 4, 22, 'network', 'off by default', kw=14, note='per-role list')
    kv(t, 4, 23, 'workers', '6 ready · 2 busy', kw=14)
    kv(t, 4, 24, 'agent host', 'Anthropic-managed', kw=14)
    kv(t, 4, 26, 'tool policy', 'auto · ask · server-checked', kw=14)
    kv(t, 4, 27, 'middleware', 'pii-scrub, cost-tagger', kw=14)
    t.box(57, 19, 54, 14, BORDER, title='telemetry')
    kv(t, 60, 21, 'otel export', 'grafana.hal.internal', kw=13)
    kv(t, 60, 22, 'spans', 'API + SDK + tools', kw=13)
    kv(t, 60, 23, 'audit log', 'append-only · 400 days', kw=13)
    kv(t, 60, 25, 'alerts', 'budget, key leak, odd hours', kw=13)
    t.put(60, 27, 'alert: Kiran\'s key used from new IP', WARN)
    t.put(60, 28, '→ auto-suspended, admin notified', DIM)
    status(t, 39, [('◆ ', VIOLET_L), ('admin', FG), ('  ·  security', DIM)], 'ZDR on · ap-south ')
    return t


# ============================================================ GUESTS (external, bring-your-own)
@screen('34_admin_guests', 'Guests — invite people outside HAL, bring-your-own compute',
        ['Guest role (external)', 'Bring-your-own: local / own API key / own Claude Code', 'No org budget', 'Guest expiry & isolation'])
def admin_guests(f=0):
    t = Term(COLS, R); header(t, model='admin console', who='sanjay', r='Admin')
    t.segs(2, 2, [('hal admin', WHITE, True), ('  ›  guests', DIM), ('  (4)', TURQ)])
    rows = [[('Aarav', WHITE, True), ('KU ILPRL', FG), ('own key', TURQ), ('active', OK), ('29 d', DIM), ('$0', OK)],
            [('Meera', WHITE, True), ('TU CDL', FG), ('local', TURQ), ('active', OK), ('12 d', DIM), ('$0', OK)],
            [('Dorje', WHITE, True), ('Tarka', FG), ('claude code', TURQ), ('invited', WARN), ('30 d', DIM), ('$0', OK)],
            [('Liam', WHITE, True), ('freelance', FG), ('—', DIM), ('expired', BAD), ('—', DIM), ('$0', OK)]]
    table(t, 3, 4, [('guest', 10, 'l'), ('from', 11, 'l'), ('backend', 12, 'l'), ('status', 8, 'l'), ('left', 5, 'r'), ('org cost', 8, 'r')], rows)
    t.box(68, 4, 43, 9, BORDER, title='org budget')
    t.segs(71, 6, [('$0', OK, True), ('  spent on guests, ever', DIM)])
    t.put(71, 7, 'Guests pay for their own models.', FG)
    t.put(71, 8, 'The HAL gateway refuses any org', FG)
    t.put(71, 9, 'key on a guest session.', FG)
    t.put(71, 11, 'x extend   r revoke   p promote', FAINT)
    t.box(1, 13, COLS - 2, 21, TURQ, title='◆ invite a guest', tfg=TURQ)
    Y.draw(t, 4, 15, 'keys', f)
    kv(t, 40, 15, 'email', 'dorje@tarka.ai', vfg=WHITE)
    kv(t, 40, 16, 'from', 'Tarka', note='ecosystem partner')
    kv(t, 40, 17, 'expires', '30 days', note='← → 7 / 30 / 90')
    t.put(40, 19, 'backends they may use', DIM)
    for i, (b, d) in enumerate([('local model', 'their own GPU'), ('own Anthropic API key', 'billed to them'), ('Claude Code', 'their own login, via /claude')]):
        t.segs(52, 20 + i, [('▣ ', TURQ), (f'{b:<22}', FG), (d, DIM)])
    t.segs(52, 23, [('□ ', FAINT), ('managed HAL key', FAINT), ('   not available for guests', FAINT)])
    t.segs(40, 24, [('mode', DIM)]); t.segs(52, 24, [('auto', TURQ, True), ('  on by default — it\'s their own machine and key', DIM)])
    t.put(40, 25, 'access', DIM)
    t.segs(52, 25, [('✓ ', OK), ('their own repo & files   ', FG), ('✓ ', OK), ('public Commons shelf', FG)])
    t.segs(52, 26, [('✗ ', BAD), ('internal Commons   ', DIM), ('✗ ', BAD), ('org MCP · vaults · cluster', DIM)])
    t.segs(52, 27, [('✗ ', BAD), ('member list, usage and other sessions', DIM)])
    opts(t, 40, 29, ['Send invite link', 'Copy invite code', 'Cancel'], 0, 50)
    status(t, 39, [('◆ ', VIOLET_L), ('admin', FG), ('  ·  guests', DIM)], 'guests cost the org $0 ')
    return t


@screen('35_guest_experience', 'What a guest sees — three backends, clear boundaries, upgrade path',
        ['Guest onboarding', 'Guest auto mode', 'Guest boundaries', 'Guest expiry', 'Request membership'])
def guest_side(f=0):
    t = Term(COLS, R)
    t.box(1, 1, COLS - 2, 20, BORDER, title='Welcome to HAL', rtitle='guest · 30 days')
    Y.draw(t, 4, 3, 'idle', f)
    t.segs(40, 3, [('Namaste, Dorje!  ', WHITE, True)]); role(t, 57, 3, 'Guest')
    t.put(40, 4, 'Sanjay at Himalaya AI Labs invited you to try HAL.', DIM)
    t.put(40, 6, 'Pick how HAL runs models — you bring the compute:', WHITE, bold=True)
    items = [('Local model on this machine', 'free · llama.cpp found · himalaya-gemma4 available', True),
             ('My own Anthropic API key', 'billed to you · stored in your keychain', False),
             ('My Claude Code login', 'HAL drives your claude CLI and mirrors it', False)]
    for i, (a, b, sel) in enumerate(items):
        y = 8 + i * 3
        if sel:
            t.fill(40, y, 68, 2, mix(NAVY, TURQ, .14))
        t.segs(40, y, [('❯ ' if sel else '  ', TURQ, True), (f'{i + 1}. ', DIM), (a, WHITE if sel else FG, sel)])
        t.put(45, y + 1, b, DIM)
    t.segs(40, 17, [('✗ ', FAINT), ('HAL managed key — members only', FAINT)])
    t.put(40, 18, 'HAL never charges you or the lab for a guest session.', FAINT)
    toast(t, 2, 22, COLS - 4, 'info', 'Commons: public shelf only', '42 findings HAL has made public. Internal findings and team skills are members-only.')
    toast(t, 2, 25, COLS - 4, 'ok', 'Auto mode on  ·  HAL edits and runs commands without asking', 'Still asks before: deleting outside this folder, force-push, or over $5 on your key. ⇧tab to switch.')
    toast(t, 2, 28, COLS - 4, 'warn', 'Guest access ends in 3 days', 'Your local settings stay on your machine. Press m to ask for membership, x to ask for more time.')
    prompt(t, 33, 'Ask HAL to build, fix or explain something…')
    status(t, 39, [('◆ ', TURQ), ('guest', FG), ('  ·  ', DIM), ('auto mode', OK), ('  ·  local · himalaya-gemma4-4b-it', DIM)], 'org cost $0 · 27 days left ')
    return t


# ============================================================ TEAMS (who can see what)
TEAMS = ['Vision', 'Voice', 'Pretraining', 'Embedding', 'Tokenizer', 'Benchmark', 'Safety & Align', 'Project Dev', 'Agentic', 'Fullstack']
TCOL = {'Vision': hx('#7FB2FF'), 'Voice': hx('#B08AF0'), 'Pretraining': hx('#46B8CA'), 'Embedding': hx('#8BC2C8'), 'Tokenizer': TURQ,
        'Benchmark': hx('#93CB90'), 'Safety & Align': hx('#F28B9B'), 'Project Dev': hx('#F2C46D'), 'Agentic': hx('#5C9DFF'), 'Fullstack': hx('#C9D6E3')}


def team(t, x, y, name):
    return badge(t, x, y, name, NAVY, TCOL[name])


@screen('36_admin_teams', 'Teams — leads, members, budget pools and team-owned resources',
        ['Teams', 'Team leads (scoped admins)', 'Team budget pools', 'Team-owned repos, MCP, skills, vaults, GPU queues', 'Members in several teams'])
def admin_teams(f=0):
    t = Term(COLS, R); header(t, model='admin console', who='sanjay', r='Admin')
    t.segs(2, 2, [('hal admin', WHITE, True), ('  ›  teams', DIM), ('  (10)', TURQ)])
    data = [('Vision', 'Rabin', 6, 900, 512, 'team'), ('Voice', 'Sita', 4, 600, 221, 'team'), ('Pretraining', 'Bibek', 7, 1500, 1190, 'team'),
            ('Embedding', 'Nisha', 3, 400, 96, 'team'), ('Tokenizer', 'Kiran', 4, 1200, 459, 'team'), ('Benchmark', 'Prakriti', 3, 500, 188, 'all HAL'),
            ('Safety & Align', 'Asmita', 3, 700, 340, 'sealed'), ('Project Dev', 'Suman', 5, 300, 64, 'team'), ('Agentic', 'Bibek', 4, 800, 402, 'team'),
            ('Fullstack', 'Roshan', 5, 400, 233, 'team')]
    rows = []
    for n, lead, m, pool, sp, vis in data:
        vc = {'team': DIM, 'all HAL': OK, 'sealed': BAD}[vis]
        rows.append([(n, TCOL[n], False, 'badge'), (lead, FG), (str(m), FG), (f'${sp}', FG), (f'/ ${pool}', DIM), (vis, vc)])
    t.fill(2, 10, 64, 1, mix(NAVY, TURQ, .14))
    table(t, 3, 4, [('team', 15, 'l'), ('lead', 9, 'l'), ('ppl', 3, 'r'), ('spent', 6, 'r'), ('pool', 7, 'l'), ('default', 8, 'l')], rows, zebra=False)
    t.put(2, 10, '❯', TURQ, bold=True)
    t.box(68, 4, 43, 13, BORDER, title='how it fits together')
    for i, (a, b) in enumerate([('role', 'what you can do'), ('team', 'what you can see'), ('lead', 'admin for one team'), ('pool', 'team budget, split per member'),
                                ('default', 'findings stay in the team'), ('sealed', 'nothing leaves, not even titles')]):
        t.segs(71, 5 + i * 2, [(f'{a:<8}', TURQ, True), (b, FG)])
    t.box(1, 17, COLS - 2, 17, TURQ, title='◆ Tokenizer team', tfg=TURQ, rtitle='lead: Kiran · pool $1,200')
    t.put(4, 19, 'members', DIM)
    mem = [('Kiran', 'Engineer', 'lead'), ('Anisha', 'Researcher', ''), ('Prakriti', 'Researcher', 'also Benchmark'), ('Sujan', 'Intern', '')]
    for i, (n, r_, note) in enumerate(mem):
        t.put(4, 20 + i, f'{n:<10}', WHITE); role(t, 14, 20 + i, r_)
        if note:
            t.put(28, 20 + i, note, TURQ if note == 'lead' else DIM)
    t.put(4, 25, 'budget pool', DIM)
    for i, (n, v, c) in enumerate([('Kiran', 180, 400), ('Anisha', 212, 400), ('Prakriti', 47, 250), ('Sujan', 20, 50)]):
        t.put(4, 26 + i, f'{n:<10}', FG); meter(t, 14, 26 + i, 14, v / c); t.put(30, 26 + i, f'${v}/{c}', DIM)
    t.put(4, 31, 'lead can top up within the pool', FAINT)
    t.put(44, 19, 'owned by the team', DIM)
    res = [('repos', 'HimalayaAI/tokenizer · nepali-normalise'), ('commons', '186 findings · default: team only'), ('skills', 'nepali-normalise · tok-bench'),
           ('mcp', 'github (these repos) · hf-hub'), ('vaults', 'hf-write-token (tokenizer org)'), ('gpu queue', 'hal-cluster/tok · 2×A100')]
    for i, (k, v) in enumerate(res):
        t.segs(44, 20 + i, [(f'{k:<10}', TURQ), (v, FG)])
    t.put(44, 27, 'shared with', DIM)
    x = 56
    for n, how in [('Benchmark', '⇄'), ('Pretraining', '→')]:
        x = team(t, x, 27, n) + 1; x = t.put(x, 27, how + '  ', DIM)
    t.put(44, 28, '⇄ both ways   → they can read ours', FAINT)
    t.put(44, 30, 'n add  m move  s sharing  l lead  g guest', FAINT)
    status(t, 39, [('◆ ', VIOLET_L), ('admin', FG), ('  ·  teams', DIM)], '10 teams · 44 members ')
    return t


@screen('37_team_sharing', 'Team-to-team sharing — default deny, leads open links, Safety stays sealed',
        ['Cross-team sharing matrix', 'Default deny', 'Sealed team (Safety & Alignment)', 'Two-person approval', 'Team policy as code'])
def team_sharing(f=0):
    t = Term(COLS, R); header(t, model='admin console', who='sanjay', r='Admin')
    t.segs(2, 2, [('hal admin', WHITE, True), ('  ›  teams  ›  sharing', DIM)])
    short = ['VIS', 'VOI', 'PRE', 'EMB', 'TOK', 'BEN', 'SAF', 'PRJ', 'AGT', 'FUL']
    t.put(4, 4, 'owner ↓ reader →', DIM)
    x0 = 23
    for j, sname in enumerate(short):
        t.put(x0 + j * 5, 4, sname, TCOL[TEAMS[j]], bold=True)
    share = {('Tokenizer', 'Benchmark'): 'S', ('Benchmark', 'Tokenizer'): 'S', ('Tokenizer', 'Pretraining'): 'S', ('Pretraining', 'Tokenizer'): 'S',
             ('Embedding', 'Agentic'): 'S', ('Agentic', 'Embedding'): 'R', ('Vision', 'Voice'): 'R', ('Voice', 'Vision'): 'R',
             ('Agentic', 'Fullstack'): 'S', ('Fullstack', 'Agentic'): 'S', ('Project Dev', 'Fullstack'): 'S', ('Fullstack', 'Project Dev'): 'S',
             ('Pretraining', 'Embedding'): 'R', ('Safety & Align', 'Benchmark'): 'X'}
    for i, ow in enumerate(TEAMS):
        y = 6 + i * 2
        team(t, 4, y, ow)
        for j, vw in enumerate(TEAMS):
            x = x0 + j * 5
            if ow == vw:
                t.put(x + 1, y, '■', TCOL[ow]); continue
            if ow == 'Benchmark':
                k = 'S'
            elif ow == 'Safety & Align' or vw == 'Safety & Align' and ow != 'Benchmark':
                k = 'X' if ow == 'Safety & Align' else share.get((ow, vw), '·')
            else:
                k = share.get((ow, vw), '·')
            sym, col = {'S': ('●', OK), 'R': ('◐', WARN), 'X': ('✗', BAD), '·': ('·', FAINT)}[k]
            t.put(x + 1, y, sym, col)
    lx = 75
    t.box(lx - 2, 4, COLS - lx + 1, 14, BORDER, title='legend')
    for i, (sym, col, d) in enumerate([('■', TURQ, 'own team'), ('●', OK, 'shared — appears in search'), ('◐', WARN, 'on request — title only'),
                                        ('·', FAINT, 'not shared — invisible'), ('✗', BAD, 'sealed — invisible, no titles')]):
        t.segs(lx, 6 + i * 2, [(sym + '  ', col, True), (d, FG)])
    t.put(lx, 16, 'Benchmark shares results with all.', DIM)
    t.box(lx - 2, 19, COLS - lx + 1, 15, BAD, title='Safety & Alignment · sealed', tfg=BAD)
    for i, l in enumerate(['red-team prompts, jailbreaks and', 'eval sets never leave the team', '', 'admins see the team, not the', 'content; reading it needs the',
                           'lead + one admin to approve', '', 'own encryption key · own audit']):
        t.put(lx, 21 + i, l, FG if l else DIM)
    t.box(1, 27, 70, 7, BORDER, title='policy as code', rtitle='~/.hal/org/teams.toml')
    for i, c in enumerate(['[team.tokenizer]  lead="kiran"  share={benchmark="both"}',
                           '[team.safety]     sealed=true  approve=["lead","admin"]',
                           '[defaults]        findings="team"  cross_team="deny"']):
        t.put(3, 29 + i, c[:67], TEAL if c.startswith('[') else FG)
    status(t, 39, [('◆ ', VIOLET_L), ('admin', FG), ('  ·  sharing', DIM)], 'changes need the owner team lead ')
    return t


@screen('38_member_teams', 'Member view — team switcher, team-scoped Commons search, sharing a finding',
        ['Team switcher (multi-team members)', 'Team-scoped Commons search', 'Request cross-team access', 'Share to team / teams / all HAL / public shelf'])
def member_teams(f=0):
    t = Term(COLS, R)
    t.segs(1, 0, [('◆ HAL', TURQ, True), ('  v0.1.0   ', DIM), (SON, BLUE_L), ('   ~/code/nepali-tokenizer', DIM)])
    x = t.put(COLS - 38, 0, 'prakriti ', FG); x = team(t, x, 0, 'Tokenizer'); x = t.put(x, 0, ' ▾ ', DIM); role(t, x, 0, 'Researcher')
    t.box(60, 1, 51, 7, BORDER, title='switch team', rtitle='ctrl+g')
    t.segs(62, 3, [('❯ ', TURQ, True)]); team(t, 64, 3, 'Tokenizer'); t.put(77, 3, 'pool $250 · 186 findings', DIM)
    t.put(62, 4, '  ', FG); team(t, 64, 4, 'Benchmark'); t.put(77, 4, 'pool $150 · 94 findings', DIM)
    t.put(64, 6, 'switching changes Commons, MCP, vaults and pool', FAINT)
    user(t, 9, 'what do we know about matra handling in tokenizers?')
    t.box(1, 11, COLS - 2, 13, BORDER, title='◆ commons · team-scoped search', rtitle='as Tokenizer')
    t.segs(4, 13, [('your team  ', DIM)]); team(t, 15, 13, 'Tokenizer')
    t.segs(4, 14, [('◆ ', TURQ), ('Matra handling in sentencepiece', WHITE), ('   Kiran · 12d · conflict flagged', DIM)])
    t.segs(4, 15, [('◆ ', TURQ), ('Why gemma4 splits ksha', WHITE), ('   Rojina · 3w', DIM)])
    t.segs(4, 17, [('shared with you  ', DIM)]); team(t, 21, 17, 'Pretraining')
    t.segs(4, 18, [('◆ ', TURQ), ('Matra frequency in the HimalayaGPT corpus', WHITE), ('   Bibek · 5d', DIM)])
    t.segs(4, 20, [('other teams  ', DIM)]); team(t, 17, 20, 'Voice')
    t.segs(4, 21, [('◐ ', WARN), ('1 finding: "Matra errors in ASR transcripts"', FG), ('   on request', DIM)])
    t.segs(4, 22, [('r', NAVY, True, TURQ), (' ask Sita (Voice lead) for access', FG), ('   — sealed and unshared teams are never listed', FAINT)])
    t.box(1, 25, COLS - 2, 10, TURQ, title='◆ share this finding', tfg=TURQ)
    vis = [('only me', False, ''), ('Tokenizer team', True, 'default'), ('Tokenizer + Benchmark', False, 'your two teams'),
           ('all of HAL', False, 'lead approves'), ('public shelf (guests)', False, 'lead + admin approve')]
    for i, (v, on, note) in enumerate(vis):
        t.segs(4, 27 + i, [('◉ ' if on else '○ ', TURQ if on else DIM), (f'{v:<24}', WHITE if on else FG), (note, DIM)])
    t.put(56, 27, 'HAL checks before sharing:', DIM)
    t.segs(56, 28, [('✓ ', OK), ('no secrets or keys in the text', FG)])
    t.segs(56, 29, [('✓ ', OK), ('no Safety-team sources cited', FG)])
    t.segs(56, 30, [('✓ ', OK), ('source repo is visible to readers', FG)])
    prompt(t, 36)
    status(t, 39, [('◆ ', TURQ), ('Tokenizer', FG), ('  ·  researcher', DIM)], 'pool $47 / $250 ')
    return t


@screen('39_settings_sharing', '/settings › sharing — choose which teams see your findings',
        ['Sharing settings', 'Default visibility per member', 'Per-team share toggles', 'Per-project overrides', 'Auto-share mode', 'Lead/admin limits shown'])
def settings_sharing(f=0):
    t = Term(COLS, R)
    t.segs(1, 0, [('◆ HAL', TURQ, True), ('  v0.1.0   ', DIM), (SON, BLUE_L), ('   ~/code/nepali-tokenizer', DIM)])
    x = t.put(COLS - 38, 0, 'prakriti ', FG); x = team(t, x, 0, 'Tokenizer'); x = t.put(x, 0, ' ▾ ', DIM); role(t, x, 0, 'Researcher')
    t.segs(2, 2, [('/settings', WHITE, True), ('  ›  sharing', DIM)])
    tabs = ['general', 'models', 'sharing', 'yeti', 'keys']
    x = 60
    for tb in tabs:
        x = (badge(t, x, 2, tb, NAVY, TURQ) if tb == 'sharing' else t.put(x, 2, f' {tb} ', DIM)) + 1
    # left: my choices
    t.box(1, 4, 68, 31, BORDER, title='my findings')
    t.put(4, 6, 'when HAL finishes a task', WHITE, bold=True)
    for i, (o, on) in enumerate([('ask me each time', True), ('share automatically using the rules below', False), ('never share — keep everything private', False)]):
        t.segs(4, 7 + i, [('◉ ' if on else '○ ', TURQ if on else DIM), (o, WHITE if on else FG)])
    t.put(4, 11, 'share new findings with', WHITE, bold=True)
    t.put(4, 12, 'space toggles · teams you can choose are set by your leads', FAINT)
    teams_rows = [('Tokenizer', 'on', 'your team · always'), ('Benchmark', 'on', 'your team'), ('Pretraining', 'on', 'shared by lead'),
                  ('Embedding', 'off', 'needs lead approval'), ('Vision', 'off', 'needs lead approval'), ('Voice', 'off', 'needs lead approval'),
                  ('Agentic', 'off', 'needs lead approval'), ('Safety & Align', 'lock', 'sealed team')]
    for i, (tn, st, note) in enumerate(teams_rows):
        y = 13 + i
        if i == 3:
            t.fill(3, y, 64, 1, mix(NAVY, TURQ, .14)); t.put(3, y, '❯', TURQ, bold=True)
        mark, mc = {'on': ('▣', TURQ), 'off': ('□', DIM), 'lock': ('⊘', BAD)}[st]
        t.put(5, y, mark, mc, bold=True); team(t, 7, y, tn); t.put(25, y, note, DIM if st != 'lock' else BAD)
    t.put(4, 21, 'all of HAL', DIM); t.put(18, 21, '□  lead approves each one', FG)
    t.put(4, 22, 'public shelf', DIM); t.put(18, 22, '□  lead + admin approve · guests read', FG)
    t.put(4, 24, 'per-project overrides', WHITE, bold=True)
    ov = [('~/code/nepali-tokenizer', 'rules above', TURQ), ('~/code/asr-eval', 'only me', WARN), ('~/code/client-xyz', 'never share', BAD)]
    for i, (p, v, c) in enumerate(ov):
        t.segs(4, 25 + i, [(f'{p:<28}', FG), (v, c)])
    t.put(4, 28, 'a  add project   d remove', FAINT)
    t.put(4, 30, 'never share findings that mention', WHITE, bold=True)
    t.segs(4, 31, [('paths  ', DIM), ('data/private/**  .env*  secrets/', TEAL)])
    t.segs(4, 32, [('tags   ', DIM), ('#client  #unpublished', TEAL)])
    # right: preview + limits
    t.box(70, 4, 41, 13, TURQ, title='◆ who will see it', tfg=TURQ)
    t.put(72, 6, 'your next finding in this repo:', DIM)
    for i, (tn, n) in enumerate([('Tokenizer', 4), ('Benchmark', 3), ('Pretraining', 7)]):
        team(t, 72, 8 + i, tn); t.put(89, 8 + i, f'{n} people', FG)
    t.segs(72, 12, [('13 people', WHITE, True), (' · 3 teams', DIM)])
    t.put(72, 14, 'not Embedding, Vision, Voice,', DIM)
    t.put(72, 15, 'Agentic, Safety or guests', DIM)
    t.box(70, 18, 41, 17, BORDER, title='limits from your leads')
    lim = [('Kiran', 'Tokenizer lead', ['may share to Benchmark,', 'Pretraining without asking']),
           ('Prakriti', 'Benchmark lead', ['results may go to all HAL']),
           ('Sanjay', 'admin', ['Safety sealed · public needs', 'lead + admin'])]
    y = 20
    for n, r_, ls in lim:
        t.segs(72, y, [(n + ' ', WHITE, True), (r_, DIM)]); y += 1
        for l in ls:
            t.put(74, y, l, FG); y += 1
        y += 1
    t.put(72, 32, 'r request another team', FAINT)
    t.put(2, 36, 'existing findings  ', DIM); t.put(21, 36, '186 shared with Tokenizer', FG)
    t.segs(48, 36, [('b', NAVY, True, TURQ), (' apply these rules to old findings too', FG)])
    t.put(2, 37, 'changes are logged · teammates who already read a finding keep their notes', FAINT)
    status(t, 39, [('◆ ', TURQ), ('settings', FG), ('  ·  sharing', DIM)], 'saved · syncs to all your devices ')
    return t


@screen('33_yeti_sheet', 'The Yeti — new design, 19 animations',
        ['Mascot per function'])
def yeti_sheet(f=0):
    ks = Y.ORDER + Y.ORDER2
    cw, chh = 37, 17
    rows_n = (len(ks) + 2) // 3
    t = Term(COLS, rows_n * chh + 4)
    t.segs(2, 1, [('◆ The Yeti', WHITE, True), ('  — original pixel design · brand-blue scarf · one animation per function', DIM)])
    for i, k in enumerate(ks):
        P = Y.POSES[k]
        cx, cy = 1 + (i % 3) * cw, 3 + (i // 3) * chh
        t.box(cx, cy, cw - 1, chh - 1, BORDER, title=P['fn'], tfg=TURQ)
        Y.draw(t, cx + 1, cy + 1, k, f)
        t.segs(cx + 2, cy + 13, [('◐◓◑◒'[f % 4] + ' ', TURQ), (P['verb'][:31] + '…', WHITE, True)])
        t.put(cx + 2, cy + 14, P['blurb'][:33], DIM)
    return t


def render_all(which=None):
    os.makedirs(OUT, exist_ok=True)
    for name, title, feats, fn in SCREENS:
        if which and name not in which:
            continue
        fn(0).render(title='hal — ' + title.split(' — ')[0].split(' · ')[0]).save(OUT + name + '.png')


if __name__ == '__main__':
    render_all(sys.argv[1:] or None)
