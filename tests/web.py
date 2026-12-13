"""Synthetic account, actual HTTPS, cookie, event stream, React and ZIP handling."""
from pathlib import Path
from tempfile import TemporaryDirectory
import io, json, os, secrets, socket, subprocess as sp, sys, time, zipfile
import requests

ROOT = Path(__file__).resolve().parents[1]
os.chdir(ROOT)
def run(*args, **kw):
    return sp.run(args, check=True, **kw)

def wait(f, seconds=12):
    until=time.monotonic()+seconds
    while time.monotonic()<until:
        try:
            if value:=f(): return value
        except requests.ConnectionError: pass
        time.sleep(.1)
    raise RuntimeError('Condition not reached')

def fixture(binary, root, port):
    global url,ca,admin
    url=f'https://localhost:{port}'
    cfg=root/'config/tutabridge'
    cfg.mkdir(parents=True)
    (cfg/'config.toml').write_bytes(Path('docker/config.toml').read_bytes())
    admin=secrets.token_urlsafe(27)
    (root/'admin-password').write_text(admin)
    ca=str(cfg/'ca.pem')
    env=dict(os.environ,TB_FIXTURE='synthetic',TB_HOST='localhost',TB_WEB_PORT=str(port),
             TB_LISTEN=f'127.0.0.1:{port}',TB_UI=str(ROOT/'ui/dist-web'),HOME=str(root),
             TUTABRIDGE_DATA_DIR=str(root),XDG_CONFIG_HOME=str(root/'config'))
    run('docker/web-tls.sh',cfg,env=env)
    log=(root/'service.log').open('wb')
    p=sp.Popen([binary,'--ignored','--exact','server::tests::fixture_server','--nocapture'],env=env,stdout=log,stderr=sp.STDOUT)
    return p

def client():
    s=requests.Session()
    s.trust_env=False
    s.verify=ca
    s.headers.update(Origin=url)
    return s

def signed_in():
    c=client()
    r=c.post(url+'/api/login',json={'password':admin})
    assert r.status_code==204, r.status_code
    assert all(x in r.headers['Set-Cookie'] for x in ('__Host-', 'Secure','HttpOnly','SameSite=Strict'))
    c.headers['X-CSRF-Token']=c.get(url+'/api/session').json()['csrf']
    return c

def protocol(root):
    guest=client()
    assert guest.get(url+'/').ok
    for target in ['session','status','events','download','certificate']:
        assert guest.get(url+'/api/'+target,stream=True).status_code==401
    for target in ['stop','settings','start','answer','reveal','export','rotate','renew','logout']:
        assert guest.post(url+'/api/'+target,json={}).status_code==401
    c=signed_in()
    other=signed_in()
    def state():return c.get(url+'/api/status').json()
    def phase(name):wait(lambda:state()['phase']==name)
    def post(path,expected=204,**kw):
        r=c.post(url+'/api/'+path,json=kw)
        assert r.status_code==expected,(path,r.status_code)
        return r
    phase('setup')
    assert c.get(url+'/api/certificate').content==Path(ca).read_bytes()
    assert c.post(url+'/api/stop',json={},headers={'X-CSRF-Token':''}).status_code==403
    assert c.post(url+'/api/start',json={},headers={'Origin':'https://other.invalid'}).status_code==403
    assert c.get(url+'/api/events',headers={'Origin':'https://other.invalid'}).status_code==403
    assert c.get(url+'/api/download?path=/etc/passwd').status_code==403
    assert c.get(url+'/api/status').headers['Cache-Control']=='no-store'
    assert not c.options(url+'/api/start').headers.get('Access-Control-Allow-Origin')
    post('settings',422,api_url='https://invalid.invalid',sync_limit=1,strict=False)
    post('settings',400,sync_limit=100001,strict=False)
    post('settings',sync_limit=27,strict=True)
    assert state()['sync_limit']==27
    post('start',400,email='../person@bad.invalid',password='decline')
    account='sample@example.invalid'
    def begin(password):return post('start',202,email=account,password=password).json()['id']
    begin('decline');phase('setup')
    assert 'failed' in state()['error'] and not state()['email']
    j=begin('second');phase('totp')
    post('start',409,email=account,password='second')
    assert not other.get(url+'/api/status').json()['attempt']['id']
    assert other.post(url+'/api/answer',json={'id':j,'code':'000000'}).status_code==409
    post('answer',409,id='stale',code='000000')
    post('answer',400,id=j,code='abcd')
    post('answer',202,id=j,code='654321');phase('setup')
    assert 'rejected' in state()['error']
    j=begin('second');phase('totp');post('answer',202,id=j);phase('setup')
    assert 'cancelled' in state()['error']
    begin('slow');phase('setup')
    assert 'expired' in state()['error']
    begin('limit');phase('setup')
    assert 'busy' in state()['error']
    post('start',429,email=account,password='decline')
    assert account not in (root/'config/tutabridge/config.toml').read_text()
    post('renew')
    post('logout')
    assert c.get(url+'/api/status').status_code==401
    for _ in range(6):assert guest.post(url+'/api/login',json={'password':'wrong'}).status_code==401
    assert guest.post(url+'/api/login',json={'password':'wrong'}).status_code==429
    print('PASS access controls, sign-in isolation, failures, TOTP, timeout, cancellation, limits, settings, logout',flush=True)

def browser(root):
    from playwright.sync_api import sync_playwright
    home=root/'client'
    db=home/'.pki/nssdb'
    db.mkdir(parents=True)
    run('certutil','-d','sql:'+str(db),'-N','--empty-password')
    run('certutil','-d','sql:'+str(db),'-A','-t','C,,','-n','TB test CA','-i',ca)
    env=dict(os.environ,HOME=str(home),XDG_CONFIG_HOME=str(home/'.config'))
    output=os.getenv('TB_SHOTS')
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=os.getenv('CHROMIUM'),env=env,args=['--no-proxy-server'])
        context=browser.new_context(viewport={'width':1136,'height':552},device_scale_factor=2)
        p=context.new_page()
        p.set_default_timeout(6000)
        errors=[]
        p.on('pageerror',lambda error:errors.append(str(error)))
        def click(s):p.get_by_role('button',name=s,exact=True).click()
        def shot(name):
            if output:
                p.evaluate("document.fonts.ready")
                p.screenshot(path=str(Path(output)/(name+'.png')),animations='disabled')
        def narrow(label):
            for w in [320,375,430,768]:
                p.set_viewport_size({'width':w,'height':740})
                assert p.evaluate('document.documentElement.scrollWidth <= innerWidth'),(label,w)
                if w==375:shot('mobile-'+label)
            p.set_viewport_size({'width':1136,'height':552})
        p.goto(url)
        narrow('admin')
        p.fill('#admin',admin);click('Sign in')
        p.wait_for_selector('#email')
        narrow('setup')
        p.fill('#email','demo@example.invalid');p.fill('#password','second')
        click('Start bridge')
        p.wait_for_selector('#totp')
        j=p.evaluate("fetch('/api/status').then(r=>r.json()).then(s=>s.attempt.id)")
        p.reload();p.wait_for_selector('#totp')
        q=context.new_page()
        q.goto(url);q.wait_for_selector('#totp')
        assert q.evaluate("fetch('/api/status').then(r=>r.json()).then(s=>s.attempt.id)")==j
        p.fill('#totp','123456');click('Verify & sign in')
        p.wait_for_selector('.hero');q.wait_for_selector('.hero');q.close()
        assert p.evaluate("Object.keys(localStorage).length+Object.keys(sessionStorage).length")==0
        p.wait_for_selector('.feed-row');narrow('live');shot('live')
        click('Connect');narrow('connect');shot('connect')
        click('Show')
        pw1=p.locator('.password-mono').inner_text()
        assert pw1 and '•' not in pw1
        status=p.evaluate("fetch('/api/status').then(r=>r.text())")
        assert all(x not in status for x in [admin,pw1,'123456','access_token','bridge_password','pass_path'])
        click('Hide')
        click('Backup');click('Export mailbox')
        p.wait_for_selector('progress')
        outsider=signed_in()
        assert outsider.post(url+'/api/export',json={}).status_code==409
        p.wait_for_selector('a[download]')
        narrow('backup');shot('backup')
        assert outsider.get(url+'/api/download').status_code==404
        with p.expect_download() as dl:p.locator('a[download]').click()
        with zipfile.ZipFile(io.BytesIO(dl.value.path().read_bytes())) as z:
            assert len(z.namelist())==3 and all(b'Synthetic' in z.read(n) for n in z.namelist())
        click('Stop');p.wait_for_selector('.dot-stopped')
        click('Settings');narrow('settings');shot('settings')
        p.fill('#limit','248');click('Save settings');p.get_by_text('Saved.',exact=False).first.wait_for()
        click('Connect');p.on('dialog',lambda dialog:dialog.accept());click('Regenerate password')
        p.get_by_text('Password replaced.',exact=False).wait_for()
        click('Show');assert pw1!=p.locator('.password-mono').inner_text()
        click('Live');click('Start bridge');p.wait_for_selector('.hero')
        click('Sign out');p.wait_for_selector('#admin')
        assert not errors,errors
        print('PASS trusted Chromium HTTPS, setup, reload, second tab, TOTP, SSE, narrow layouts, password rotation, ZIP, restart, sign-out',flush=True)
        browser.close()

def main():
    binary=sys.argv[1]
    for test in (protocol,browser):
        with TemporaryDirectory() as directory:
            with socket.socket() as sock:
                sock.bind(('127.0.0.1',0))
                port=sock.getsockname()[1]
            root=Path(directory)
            p=fixture(binary,root,port)
            try:
                wait(lambda:client().get(url+'/healthz').ok,6)
                test(root)
            finally:
                p.terminate();p.wait(timeout=10)
                log=(root/'service.log').read_text()
                if p.returncode:print(log[:220])
                assert admin not in log and '123456' not in log and 'second' not in log
                assert not any(b'123456' in path.read_bytes() or b'"second"' in path.read_bytes() for path in (root/'config').rglob('*.toml'))
if __name__=='__main__':main()
