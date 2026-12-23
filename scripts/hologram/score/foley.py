from functools import lru_cache
from studio import seconds,rate,root,destination,axis,normalize,equalize,fade,write,register,play
import numpy as np
import subprocess,random,math
from scipy import signal
from pathlib import Path

def allocate(duration):
    return np.zeros(seconds(duration),dtype='f')

def shape(x,points):
    out=np.interp(axis(len(x)),*zip(*points)).astype('f')
    return x*out

def smooth(x,rise=.004,release=.048):
    n=min(seconds(rise),len(x))
    m=min(seconds(release),len(x))
    if n:x[:n]*=fade(n)
    if m:x[-m:]*=fade(m)[::-1]
    return x

def put(dst,x,at,gain=1):
    j=seconds(at)
    i=max(0,-j)
    end=min(len(x),len(dst)-j)
    if i<end:dst[j+i:j+end]+=gain*x[i:end]

def tape(x,speed):
    if speed==1:return x.copy()
    phase=np.arange(0,len(x)-2,speed,dtype='f')
    return np.interp(phase,np.arange(len(x)),x).astype('f')

def filtered(x,hp,lp):
    if hp:x=equalize(x,hp)
    if lp:x=equalize(x,lp,'low')
    return x

def source_name(code):
    names=list((root/'field').glob(str(code)+'*'))
    if len(names)!=1:raise ValueError(names)
    return names[0]

def capture(code,start=0,span=3,speed=1,hp=32,lp=0):
    r=round(rate/speed)
    cmd=['ffmpeg','-threads','1','-loglevel','error','-ss',str(start),'-i',str(source_name(code)),'-t',str(span),'-ac','1','-ar',str(r),'-f','f32le','-']
    x=np.frombuffer(subprocess.check_output(cmd),dtype='<f4').copy()
    if not len(x) or np.max(np.abs(x))<1e-5:raise ValueError((code,start,span))
    return normalize(filtered(x,hp,lp))

@lru_cache(maxsize=42)
def hit(code,speed=1,hp=50,lp=0):
    raw=capture(code,0,1.5,speed,hp,lp)
    onset=np.argmax(np.abs(raw)>np.max(np.abs(raw))*.057)
    raw=raw[max(0,onset-50):]
    return smooth(raw,.00055,.036)

def strike(inst,n,duration=.8,seed=0):
    x,lag,send=play(inst,n,duration,random.Random(seed))
    return x

def overlap(x,span=.29):
    n=min(len(x)//3,seconds(span))
    w=np.linspace(0,np.pi/2,n,dtype='f')
    y=x[n:].copy()
    y[-n:]=np.cos(w)*x[-n:]+np.sin(w)*x[:n]
    return y

def loop(x,duration,speed=1):
    if speed!=1:x=tape(x,speed)
    return np.resize(x,seconds(duration))

def noise(rng,d,hp,lp):
    return normalize(filtered(rng.standard_normal(seconds(d),dtype='f'),hp,lp))

def modes(freq,decay,duration,ratio=1):
    t=axis(seconds(duration))
    x=np.zeros(len(t),dtype='f')
    for i,(hz,gain) in enumerate(freq):
        x+=np.sin(hz*ratio*2*np.pi*t)*gain*np.exp(-t*(1+i*.38)/decay)
    return smooth(x,.0006,.02)

def echo(x,taps,hp=130,lp=5300):
    dry=filtered(x,hp,lp)
    for at,g in taps:put(x,dry,at,g)
    return x

def level(x,rms=.09,peak=.77):
    power=np.sqrt((x*x).mean())
    if power<1e-8:raise ValueError('empty layer')
    x=x*(rms/power)
    if np.max(np.abs(x))>peak*.82:
        y=peak*np.tanh(x/peak)
        x=y*min(1.08,rms/np.sqrt((y*y).mean()))
    return x

def export(kind,name,x,repeating=False,rms=.09):
    if not repeating:smooth(x,.0017,min(.068,len(x)/rate*.106))
    x=level(x,rms)
    file=destination/'samples'/(name+'.wav')
    write(file,x)
    register('samples',name,file,len(x),1,kind=kind,loop=repeating)
    print(name,'%.3fs %.3f RMS peak %.3f'%(len(x)/rate,np.std(x),np.max(np.abs(x))))
    return x

def dapple(rng,duration,events,scale=.9,spread=.58):
    x=allocate(duration)
    for _ in range(events):
        at=rng.uniform(0,duration)
        r=rng.uniform(.42,1.62)*scale
        n=seconds(.013+.067*r)
        t=axis(n)
        impulse=2*np.pi*rng.uniform(640,1920)/r*t*(1+rng.uniform(1.2,7.5)*t)
        bubble=np.sin(impulse)*np.exp(-t*150/r)
        hit=rng.standard_normal(n,dtype='f')*np.exp(-t*460/r)
        detail=(bubble*spread+hit)*np.minimum(t*2150,1)
        put(x,detail,at,rng.uniform(.15,.82)**2)
    return normalize(filtered(x,259,11300))

def grit(rng,duration,count,low,high,width,period=.22):
    x=allocate(duration)
    for _ in range(count):
        length=width*rng.uniform(.42,1.74)
        at=rng.uniform(0,duration)
        grain=rng.standard_normal(seconds(length),dtype='f')
        grain*=np.hanning(len(grain))
        g=(.5+.5*math.sin(2*math.pi*at/period))**.53
        put(x,grain,at,(.3+.7*g)*rng.uniform(.14,1.0))
    return normalize(filtered(x,low,high))
