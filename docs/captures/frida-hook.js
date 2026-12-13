const HID = {0xB0191:'SET_FEATURE',0xB0192:'GET_FEATURE',0xB01A2:'GET_INPUT',0xB0195:'SET_OUTPUT',0xB01A1:'GET_INPUT2'};
function hex(p,n){ if(p.isNull()||n<=0) return ''; const a=new Uint8Array(p.readByteArray(Math.min(n,80))); return Array.from(a).map(b=>('0'+b.toString(16)).slice(-2)).join(' '); }
const handles = {};
function hookCreate(mod){
  const f = Process.getModuleByName(mod).findExportByName('CreateFileW'); if(!f) return;
  Interceptor.attach(f,{onEnter(a){ this.n=a[0].readUtf16String(); }, onLeave(r){ if(this.n && /hid#|vid_3151/i.test(this.n)){ handles[r.toString()]=this.n; send({t:'open',h:r.toString(),path:this.n}); } }});
}
function hookIoctl(mod){
  const f = Process.getModuleByName(mod).findExportByName('DeviceIoControl'); if(!f) return false;
  Interceptor.attach(f,{
    onEnter(a){ this.h=a[0]; this.c=a[1].toUInt32(); this.ib=a[2]; this.il=a[3].toUInt32(); this.ob=a[4]; this.ol=a[5].toUInt32(); this.br=a[6];
      if((this.c & 0xFFFF0000)===0xB0000){ send({t:'ioctl_in',h:this.h.toString(),code:HID[this.c]||this.c.toString(16),inp:hex(this.ib,this.il),il:this.il,ol:this.ol}); } },
    onLeave(r){ if((this.c & 0xFFFF0000)===0xB0000){ let n=this.ol; try{ if(!this.br.isNull()) n=this.br.readU32()||this.ol; }catch(e){}
      send({t:'ioctl_out',h:this.h.toString(),code:HID[this.c]||this.c.toString(16),ok:r.toInt32(),out:hex(this.ob,this.ol)}); } }
  });
  return true;
}
hookCreate('kernelbase.dll');
if(!hookIoctl('kernelbase.dll')) hookIoctl('kernel32.dll');
send({t:'ready'});
