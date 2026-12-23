from foley import *

def copper(rng,length):
    x=allocate(length)
    n=int(length*8)
    for _ in range(n):
        at=rng.uniform(0,length)
        slow=rng.uniform(.817,1.27)
        size=rng.uniform(.054,.22)
        g=rng.uniform(.24,.92)**2
        drop=modes([(1196,1),(1836,.56),(2483,.491),(4143,.635),(5312,.517)],size*.46,size,slow)
        put(x,drop,at,g)
        mist=smooth(noise(rng,.076,1221,9928),.001,.073)
        put(x,mist,at,g*.325)
    return normalize(x)

def temple(rng):
    duration=5.947
    x=allocate(duration)
    t=axis(len(x))
    for hz,p,rel,spread in [(146.83,.75,1.7,.449),(294,.244,1.14,1.07),(353.82,.32,1.34,.61),(437.18,.362,1.012,.79),(581.57,.133,.71,1.62),(734,.271,.92,1.774),(919.83,.203,.57,1.36),(1471,.128,.36,2.61),(2414.5,.09,.18,3.113)]:
        for detune in (-spread,0):
            note=np.sin((hz+detune)*t*(2*np.pi)+.216)*p*np.exp(-t/rel)
            x+=note
    put(x,smooth(hit('clank1',.371,154,3680)[:seconds(.418)].copy(),.001,.257),0,.473)
    put(x,strike('gong',66,2.81),.002,.673)
    x=smooth(x,.011,1.248)
    echo(x,[(.033,.207),(.094,.147),(.137,.131),(.22,.103),(.394,.08),(.721,.05),(.862,.048)],173,2737)
    t=axis(seconds(1.961))
    ir=noise(rng,1.961,71,2927)*np.exp(-t*3.5)*np.minimum(1,t*19)
    x+=.421*signal.fftconvolve(x,ir/np.linalg.norm(ir))[:len(x)]
    return x

def deck():
    rng=np.random.default_rng(7325)
    def bed(name,x,fade,rms):
        export('deck',name,overlap(x,fade),True,rms)
    x=capture('Dark',7.039,17.78,1,115,1340)
    put(x,capture('amb_rain',378.03,17.78,1,189,2490),0,.46)
    bed('alleyStill',x,1.076,.079)
    d=14.36
    x=capture('amb_rain',116.88,d,1,442,8170)
    y=grit(rng,d,1356,1450,9630,.007,.56)
    x+=.371*y+.158*dapple(rng,d,835,.74,.16)
    for _ in range(182):
        at=rng.uniform(0,d)
        tile=modes([(764,.728),(1273,.572),(2816,.516),(3134,.41)],.016,.098,rng.uniform(.53,1.847))
        put(x,normalize(tile),at,rng.uniform(.044,.48)**2)
    bed('ceramicRoof',x,.98,.083)
    d=19.37
    x=capture('Dark',121.12,d,1,1715,13272)
    x+=.223*dapple(rng,d,round(d*181),.661,.216)
    bed('silkDrizzle',x,.87,.077)
    d=11.53
    x=.416*dapple(rng,d,357,.879,.964)
    x+=.196*copper(rng,d)+.799*capture('amb_rain',147.076,d,1,633,7020)
    echo(x,[(.008,.14),(.015,.127),(.042,.076)])
    bed('rainChain',x,.726,.077)
    export('deck','bell',temple(rng),False,.073)
    x=allocate(.498)
    y=axis(seconds(.107))
    drop=np.sin(y*(1+3.16*y)*627*2*np.pi)*np.exp(-y*53)
    put(x,drop,.004,.49)
    put(x,dapple(rng,.129,11,.94,1.24),.01,.142)
    put(x,smooth(noise(rng,.215,347,4512),.012,.194),.003,.214)
    put(x,smooth(grit(rng,.132,14,1627,7200,.024),.003,.079),0,.196)
    echo(x,[(.029,.142),(.062,.106),(.121,.089)])
    export('deck','mapleDrop',x,False,.065)

if __name__=='__main__':deck()
