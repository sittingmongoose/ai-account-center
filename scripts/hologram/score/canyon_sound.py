from foley import *

def canyon(x):
    dry=x.copy()
    for at,g in [(.126,.243),(.257,.197),(.434,.163),(.531,.119),(.703,.079),(.974,.069),(1.349,.044)]:
        put(x,filtered(dry,211,5100/(1+at)),at,g)
    return x

def grains(rng,d,n):
    x=allocate(d)
    a=capture(589868,1.252,1.118,1.17,495,7800)
    b=capture(261222,14.334,1.871,1.08,386,3780)
    for _ in range(n):
        y=a if rng.uniform()<.43 else b
        k=seconds(rng.uniform(.027,.146))
        start=rng.integers(0,len(y)-k)
        z=y[start:start+k].copy()
        put(x,smooth(tape(z,rng.uniform(.69,1.347)),.004,.037),rng.uniform(0,d),rng.uniform(.071,.644))
    return normalize(x)

def stack():
    rng=np.random.default_rng(7258)
    def bed(name,x,f=.798,rms=.084):
        export('stack',name,overlap(x,f),True,rms)
    d=15.83
    x=capture('wind%',21.36,d,1,117,2218)
    x+=.092*grains(rng,d,258)
    bed('mesaDraft',x,1.46,.086)
    d=16.81
    x=capture('wind%',2.879,d,1,231,5792)
    x+=.271*grit(rng,d,1346,913,3970,.071,.67)
    put(x,smooth(capture('wind1',1.508,8.61,.701,123,587),1.56,1.67),2.26,.16)
    bed('archFlute',x,.937,.072)
    d=17.92
    x=.477*grains(rng,d,616)
    x+=.839*grit(rng,d,2815,834,5175,.019,.512)
    x+=.773*capture('wind%',8.771,d,1,472,7142)
    bed('screeGrains',x,.914,.065)
    x=capture(778358,6.636,3.115,1,59,8541)
    put(x,capture(491300,.172,3.159,1,71,1474),0,1.116)
    bed('burnerJet',x,.494,.102)
    x=allocate(2.753)
    put(x,capture(774252,0,.767,.906,253,6669),0,.67)
    export('stack','raptor',canyon(x),False,.069)
    x=allocate(1.973)
    put(x,smooth(capture('birds',6.294,1.137,1.13,1673,10246),.034,.061),0,.412)
    put(x,smooth(capture('birds',9.327,.477,1.325,1792,10242),.017,.046),.589,.197)
    export('stack','swifts',canyon(x),False,.056)
    d=5.734
    x=grit(rng,d,731,474,3550,.034,.35)
    x+=.651*capture('wind%',19.71,d,1,123,2227)
    bed('feathers',x,.517,.073)

if __name__=='__main__':stack()
