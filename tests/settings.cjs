// Exercise the bundled files in Chromium. Only the native WebView2 message port is replaced.
const {chromium} = require('playwright');
const path = require('node:path');
const assert = require('node:assert/strict');
const root = path.resolve(__dirname, '../assets/settings');
const url = 'https://settings.glass.invalid/';
const csp = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' data:; connect-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";
const current = {url:'https://desk.example/a', title:'Desk'};
const item = {url:'https://news.example/article', title:'<img src=x> News', time:1700088800};
const settings = {mode:'clear', toolbar_opacity:75, home_opacity:49, tint:'#0b2238',
  image:'', image_opacity:65, ads:true, trackers:false, record_history:true, translate:false,
  sleep_minutes:5, search:'bing', home_search:'google', auto_group:false};
const state = {type:'state', settings, current, bookmarks:[item], history:[item, {...current,time:1700020000}],
  permissions:[{origin:'https://meet.example', kind:'camera', state:'deny'}],
  exceptions:['news.example']};

async function run() {
  const errors = [];
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM || undefined});
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(2500);
    page.on('pageerror', e => errors.push(e.message));
    page.on('console', m => { if (m.type()==='error') errors.push(m.text()); });
    await page.route('**/*', route => {
      const resource = route.request().url();
      const name = resource === url ? 'index.html' : resource.slice(url.length);
      if (!resource.startsWith(url) || !['index.html','settings.js','settings.css'].includes(name)) {
        errors.push('Unexpected request '+resource);
        return route.abort();
      }
      const file = path.join(root,name);
      return route.fulfill({path:file, headers:{'Content-Security-Policy':csp, 'X-Content-Type-Options':'nosniff'}});
    });
    await page.addInitScript(() => {
      const port = new EventTarget();
      window.outbox = [];
      port.postMessage = value => window.outbox.push(value);
      window.chrome.webview = port;
    });
    const send = data => page.evaluate(data => window.chrome.webview.dispatchEvent(
      new MessageEvent('message',{data})), {...state,...data});
    const expectAction = async value => assert.deepEqual(await page.evaluate(()=>window.outbox.splice(0)),[value]);
    const control = (role,name) => page.getByRole(role,{name,exact:true});
    const click = name => control('button',name).click();
    const label = name => page.getByLabel(name,{exact:true});
    const active = async name => {
      assert.equal(await page.locator('main h1:visible').textContent(),name);
    };
    await page.goto(url);
    await expectAction({action:'ready'});
    assert(await page.getByText('Loading settings…').isVisible());
    assert.equal(await label('Search engine').inputValue(),'google');
    assert.equal(await label('Home search').inputValue(),'google');
    await send({section:'general'});
    await send({section:'general',settings:{...settings,search:'google'}});
    assert.equal(await label('Search engine').inputValue(),'google');
    assert.equal(await label('Home search').inputValue(),'google');
    await send({section:'appearance'});
    assert(!await page.getByText('Loading settings…').isVisible());
    await active('Appearance');
    if (process.env.GLASS_SETTINGS_SCREENSHOT) {
      await page.screenshot({path:process.env.GLASS_SETTINGS_SCREENSHOT});
    }
    const toolbar = control('slider','Toolbar opacity');
    const home = control('slider','Home opacity');
    assert.equal(await home.inputValue(),'49');
    const preview = () => page.locator('#preview').screenshot();
    const before = await preview();
    await toolbar.press('ArrowLeft');
    await expectAction({action:'set',key:'toolbar_opacity',value:74});
    assert.equal(await home.inputValue(),'49');
    await home.press('End');
    await expectAction({action:'set',key:'home_opacity',value:100});
    assert.notDeepEqual(await preview(),before);
    await control('radio','Frosted').press('Space');
    await expectAction({action:'set',key:'mode',value:'frosted'});
    await label('Custom tint').fill('#105daa');
    await expectAction({action:'set',key:'tint',value:'#105daa'});
    await click('Lagoon');
    await expectAction({action:'set',key:'tint',value:'#103f48'});
    assert.equal(await label('Custom tint').inputValue(),'#103f48');
    await control('radio','Solid').press('Space');
    await expectAction({action:'set',key:'mode',value:'solid'});
    assert(await toolbar.isDisabled() && await home.isDisabled());
    await click('Choose image');
    await expectAction({action:'pickImage'});
    await send({settings:{...settings,image:'C:\\Pictures\\Sunrise.png'}});
    await page.getByText('Sunrise.png',{exact:true}).waitFor();
    await control('slider','Image opacity').press('Home');
    await expectAction({action:'set',key:'image_opacity',value:0});
    await click('Remove image');
    await expectAction({action:'set',key:'image',value:''});

    await click('General');
    assert.equal(await label('Search engine').inputValue(),'bing');
    assert.equal(await label('Home search').inputValue(),'google');
    for (const value of ['off','duckduckgo','bing','google']) {
      await label('Home search').selectOption(value);
      await expectAction({action:'set',key:'home_search',value});
      assert.equal(await label('Search engine').inputValue(),'bing');
    }
    const grouping = control('switch','Group new sites by genre');
    assert.equal(await grouping.isChecked(),false);
    await grouping.press('Space');
    await expectAction({action:'set',key:'auto_group',value:true});
    await send({settings:{...settings,home_search:'off',auto_group:true}});
    assert.equal(await grouping.isChecked(),true);
    assert.equal(await label('Home search').inputValue(),'off');
    await label('Search engine').selectOption('google');
    assert.equal(await label('Home search').inputValue(),'off');
    await expectAction({action:'set',key:'search',value:'google'});
    await label('Sleep inactive tabs').selectOption('0');
    await expectAction({action:'set',key:'sleep_minutes',value:0});
    await control('switch','Translate to English').press('Space');
    await expectAction({action:'set',key:'translate',value:true});

    await send({error:'Storage full.'});
    assert.equal(await control('switch','Translate to English').isChecked(),false);
    await click('Dismiss');
    await click('Privacy');
    for (const [name,key,value] of [['Block ads','ads',false],['Block trackers','trackers',true],
      ['Save browsing history','record_history',false]]) {
      await control('switch',name).click();
      await expectAction({action:'set',key,value});
    }
    await click('Remove news.example');
    await expectAction({action:'exception',host:'news.example',enabled:false});
    await label('Hostname').fill('movies.example/path');
    await click('Add exception');
    assert(await label('Hostname').evaluate(input=>!input.validity.valid));
    await label('Hostname').fill('Movies.example');
    await click('Add exception');
    await expectAction({action:'exception',host:'movies.example',enabled:true});

    await click('Permissions');
    await send({section:'permissions'});
    assert.equal(await label('Site origin').inputValue(),'https://desk.example');
    await label('Camera for https://meet.example').selectOption('ask');
    await expectAction({action:'permission',origin:'https://meet.example',kind:'camera',state:'ask'});
    await label('Site origin').fill('https://map.example/path');
    await click('Save rule');
    assert(await label('Site origin').evaluate(input=>!input.validity.valid));
    await label('Site origin').fill('https://map.example/');
    await label('Permission').selectOption('location');
    await label('Decision').selectOption('allow');
    await click('Save rule');
    await expectAction({action:'permission',origin:'https://map.example',kind:'location',state:'allow'});

    await click('Bookmarks');
    await page.getByText(item.title,{exact:true}).waitFor();
    await click('Add bookmark');
    assert.equal(await label('Address').inputValue(),current.url);
    await click('Save bookmark');
    await expectAction({action:'bookmark',...current});
    await click('Remove '+item.title);
    await expectAction({action:'removeBookmark',url:item.url});
    await send({bookmarks:[],current:{url:'',title:''}});
    await page.getByText('No bookmarks yet').waitFor();

    await click('Add bookmark');
    assert.equal(await label('Address').inputValue(),'');
    await label('Address').fill('file:///invalid');
    await click('Save bookmark');
    assert(await label('Address').evaluate(input=>!input.validity.valid));
    await click('Cancel');
    const bookmarks = Array.from({length:1000},(_,i)=>({
      url:'https://example.test/'+i,title:'Bookmark '+i,time:1700000000
    }));
    if (process.env.GLASS_SETTINGS_BENCHMARK) {
      // Renderer and layout only, excluding native launch, JSON transport and paint.
      const samples = await page.evaluate(state => {
        const main = document.querySelector('main');
        const send = updates => window.chrome.webview.dispatchEvent(
          new MessageEvent('message',{data:{...state,...updates}}));
        const measure = task => {
          const start = performance.now();
          task();
          void main.scrollHeight;
          return +(performance.now()-start).toFixed(1);
        };
        const enter = [], refresh = [], filter = [];
        const input = document.querySelector('#bookmarks input');
        for (let i=0;i<7;i++) {
          send({section:'general'});
          void main.scrollHeight;
          enter.push(measure(()=>send({section:'bookmarks'})));
          refresh.push(measure(()=>send({})));
          filter.push(measure(()=>{
            input.value = 'book';
            input.dispatchEvent(new Event('input'));
          }));
          input.value = '';
        }
        return {enter,refresh,filter};
      }, {...state,bookmarks});
      console.log('Chromium DOM and layout, 1,000 bookmarks (ms)', samples);
    }
    await send({bookmarks});
    const first = control('button','Open Bookmark 0');
    assert(await first.isVisible());
    const last = control('button','Open Bookmark 999');
    assert.equal(await last.count(),0);
    await page.locator('main').evaluate(main=>{main.scrollTop = main.scrollHeight;});
    const pager = await control('button','Next page').boundingBox();
    assert(pager.y >= 0, 'Paging controls remain reachable at the bottom of a long list');
    await click('Next page');
    assert(await page.locator('main').evaluate(main=>main.scrollTop===0));
    assert.equal(await first.count(),0);
    await send({bookmarks,settings:{...settings,search:'google'}});
    assert.equal(await first.count(),0);
    await click('Previous page');
    assert(await first.isVisible());
    await label('Search bookmarks').fill('999');
    await last.click();
    await expectAction({action:'open',url:'https://example.test/999'});
    await label('Search bookmarks').clear();
    assert(await first.isVisible());
    await click('History');
    await label('Search history').fill('news');
    assert.equal(await page.getByText('Desk',{exact:true}).count(),0);
    await click('Open '+item.title);
    await expectAction({action:'open',url:item.url});
    await click('Remove '+item.title);
    await expectAction({action:'removeHistory',url:item.url});
    await click('Clear history');
    await page.keyboard.press('Escape');
    assert.deepEqual(await page.evaluate(()=>window.outbox),[]);
    await click('Clear history');
    await click('Clear all history');
    await expectAction({action:'clearHistory'});
    await send({history:[],error:'Unable to save this change.'});
    await page.getByRole('alert').getByText('Unable to save this change.').waitFor();
    assert(await control('button','Clear history').isDisabled());
    await click('Downloads');
    await click('Open downloads');
    await expectAction({action:'downloads'});
    await click('Network');
    for (const [name,action] of [['Open NordVPN','vpn'],['NordVPN support','vpnHelp'],['Connect','vpnConnect'],['Disconnect','vpnDisconnect'],
      ['Windows VPN settings','networkSettings']]) {
      await click(name);
      await expectAction({action});
    }
    await click('Passwords');
    await send({section:'passwords',localInstalled:true});
    await active('Passwords');
    assert.equal(await page.locator('#setup, #localWizard, #keeperRun').count(),0);
    assert.doesNotMatch(await page.locator('#passwords').innerText(),/keepass/i);
    assert.equal(await page.title(),'Passwords · Sub Search');
    if (process.env.SUB_VAULT_SCREENSHOT) {
      await page.setViewportSize({width:1320,height:970});
      await page.screenshot({path:process.env.SUB_VAULT_SCREENSHOT});
    }
    assert.equal(await page.locator('#passwords input').count(),0);
    assert.equal(await page.locator('#passwords a').count(),0);
    await page.locator('#cloudOptions summary').click();
    for (const [name,action] of [['Open Bitwarden','vaultOpen'],['Get Bitwarden','vaultDownload'],
      ['Phone setup','vaultMobile'],['Unlock guide','vaultHello'],['Import guide','vaultImport'],['Generator guide','vaultGenerator']]) {
      await click(name);
      await expectAction({action});
    }
    await click('Run check');
    await expectAction({action:'vaultCheck'});
    await send({vault:{state:'running'}});
    assert(await control('button','Checking…').isDisabled());
    const vault={state:'partial',checks:['verified','isolated','enabled','styles'],issue:'popup',cleanup:true};
    await send({vault});
    assert.match(await page.locator('#vaultStatus').innerText(),/popup/i);
    assert.equal(await page.locator('#vaultSteps .passed').count(),4);
    await send({vault:{...vault,state:'passed',issue:null,checks:[...vault.checks,'popup']}});
    assert.equal(await page.locator('#vaultSteps .passed').count(),5);
    assert.match(await page.locator('#passwords').innerText(),/autofill.*unverified/i);
    assert.equal(await page.locator('#passwords input').count(),0);
    await send({vault:{state:'failed',checks:[],issue:'hash',cleanup:true}});
    assert.match(await page.locator('#vaultStatus').innerText(),/integrity/i);
    assert.equal(await page.locator('#vaultSteps .passed').count(),0);
    await click('Extensions');
    await active('Extensions');
    await page.keyboard.press('Control+f');
    await page.keyboard.type('opacity');
    await page.keyboard.press('Enter');
    await active('Appearance');

    await click('Permissions');
    await send({section:'permissions'});
    assert.equal(await label('Site origin').inputValue(),'https://desk.example');
    await send({permissions:[]});
    await page.getByText('No saved rules').waitFor();
    await label('Find a setting').fill('transparency');
    await page.keyboard.press('Enter');
    await active('Appearance');
    await send({history:[{...item,url:'https://news.example/'+ 'w'.repeat(800)}],
      settings:{...settings,image:'C:\\Pictures\\'+'r'.repeat(250)+'.png'}});
    for (const width of [480,320]) {
      await page.setViewportSize({width,height:240});
      for (const name of ['General','Appearance','Privacy','Permissions','Bookmarks','History',
        'Downloads','Network','Passwords','Extensions']) {
        await label('Section').selectOption({label:name});
        await active(name);
        assert(await page.evaluate(()=>[document.documentElement,document.querySelector('main')]
          .every(e=>e.scrollWidth<=e.clientWidth)), name+' overflows at '+width);
      }
    }
    await click('Home');
    await expectAction({action:'home'});
    assert.deepEqual(errors,[]);
    console.log('Passed Sub Search settings, library, native action payloads, keyboard, narrow layouts and CSP in Chromium.');
  } finally {
    await browser.close();
  }
}
run().catch(e=>{console.error(e);process.exitCode=1;});
