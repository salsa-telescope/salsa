// Simulation of the electromagnetic field in the SALSA horn and dish (SALSA, Onsala Space Observatory, 2027).
// Solves Maxwell's equations by finite differences in time (FDTD). The horn, its ring and the dish are
// rotationally symmetric, so only r and z are needed, with the field varying as cos(phi) and sin(phi).
// The struts, the holes in the dish and the probe itself are not included.
//
// Build: cc -O3 -ffast-math -march=native fieldsim.c -o fieldsim -lm
// Usage: fieldsim <cell size, mm> <dish 0/1> <horn opening to dish centre, m> <time, ns> <output file> [ring plate to opening, m]
// Page:  fieldsim 2 1 0.797 42 dish.bin
#include <stdio.h>
#include <stdlib.h>
#include <math.h>
#include <complex.h>
#define C0 299792458.0
static double D=2.286,F=.85725;
int main(int c,char**v){
 double dr=atof(v[1])*1e-3;int dish=atoi(v[2]);double lip=atof(v[3]),T=atof(v[4])*1e-9;
 double pad=getenv("PAD")?atof(getenv("PAD")):0;int load=getenv("LOAD")!=0;double rmax=1.36+pad,z0=-.16-pad,z1=1.34+pad;int P=getenv("NP")?atoi(getenv("NP")):14,NR=rmax/dr,NZ=(z1-z0)/dr;size_t N=(size_t)(NR+1)*(NZ+1);
 #define I(i,k) ((size_t)(i)*(NZ+1)+(k))
 float*A[6],*Q[8];unsigned char*M[3];for(int j=0;j<6;j++)A[j]=calloc(N,4);for(int j=0;j<8;j++)Q[j]=calloc(N,4);for(int j=0;j<3;j++)M[j]=calloc(N,1);
 float*Er=A[0],*Ep=A[1],*Ez=A[2],*Hr=A[3],*Hp=A[4],*Hz=A[5];
 double a=.078,w=2.01*dr,back=lip+.278,plate=lip+(c>6?atof(v[6]):.120),ro=.180;
 for(int q=0;q<3;q++)for(int i=0;i<=NR;i++)for(int k=0;k<=NZ;k++){
  double r=(i+(q==0?.5:0))*dr,z=z0+(k+(q==2?.5:0))*dr;int m=0;
  if(dish&&r<=D/2){double s=r*r/4/F;if(z<=s&&z>=s-3.5*dr)m=1;}
  if(r>=a-1e-9&&r<=a+w&&z>=lip&&z<=back+w)m=1;                 // horn tube
  if(r<=a+w&&z>=back&&z<=back+w)m=1;                          // closed end
  if(r>=a&&r<=ro+w&&z>=plate&&z<=plate+w)m=1;                 // ring: back plate
  if(r>=ro&&r<=ro+w&&z>=plate-.106&&z<=plate+w)m=1;           // ring: outer wall
  M[q][I(i,k)]=getenv("DIP")?0:m;}
 double cfl=getenv("CFL")?atof(getenv("CFL")):.45,dt=cfl*dr/C0;int NT=T/dt;float ch=dt*C0/dr;              // E in V/m, H scaled by eta0
 // absorbing layers (CPML)
 #define PML(n,name) float*b##name=calloc(n+2,4),*c##name=calloc(n+2,4)
 PML(NR,re);PML(NR,rh);PML(NZ,ze);PML(NZ,zh);double smax=.8*4/(dr)*C0; // sigma/eps0
 #define FILL(b,c,i,d) {double x=(double)(d)/P;if(x>0){double s=smax*x*x*x,al=2*M_PI*1e8*(1-x<0?0:1-x);b[i]=exp(-(s+al)*dt);c[i]=s/(s+al)*(b[i]-1);}}
 for(int i=0;i<=NR;i++){FILL(bre,cre,i,i-(NR-P));FILL(brh,crh,i,i+.5-(NR-P));}
 for(int k=0;k<=NZ;k++){double d=k<NZ/2?P-k:k-(NZ-P);FILL(bze,cze,k,d);d=k<NZ/2?P-k-.5:k+.5-(NZ-P);FILL(bzh,czh,k,d);}
 int kl=lround((lip+.12-z0)/dr),ke=lround((back-z0)/dr),ia=lround(a/dr);float*la=calloc(NZ+2,4);if(load)for(int k=kl;k<=ke;k++){double x=(double)(k-kl)/(ke-kl);la[k]=dt*1.2e10*x*x;}
 int ks=lround(((load?lip+.09:back-.088)-z0)/dr);double kc=1.8412/a;
 int NF=27;double f[27];for(int j=0;j<26;j++)f[j]=1.20e9+j*.02e9;f[26]=1.4204e9;
 // closed surface for the far field
 int is=(rmax-.06)/dr-P,ka=P+6,kb=NZ-P-6;int nS=is,nC=kb-ka;
 double complex*S=calloc((size_t)NF*4*(2*nS+nC),sizeof*S);
 double complex*G=calloc(4*N,sizeof*G);int step=10;
 double f0=1.45e9,bw=.32e9,tau=1/(M_PI*bw),t0=4.5*tau;
 for(int n=0;n<NT;n++){
  for(int i=0;i<NR;i++)for(int k=0;k<NZ;k++){size_t o=I(i,k);
   float e1=Ep[o+1]-Ep[o],e2=Er[o+1]-Er[o];Q[0][o]=bzh[k]*Q[0][o]+czh[k]*e1;Q[1][o]=bzh[k]*Q[1][o]+czh[k]*e2;
   float e3=Ez[o+NZ+1]-Ez[o],e4=((i+1)*Ep[o+NZ+1]-i*Ep[o])/(i+.5f);Q[2][o]=brh[i]*Q[2][o]+crh[i]*e3;Q[3][o]=brh[i]*Q[3][o]+crh[i]*e4;
   Hr[o]+=ch*(e1+Q[0][o]+(i?Ez[o]/i:Ez[o+NZ+1]));
   Hp[o]+=ch*(e3+Q[2][o]-e2-Q[1][o]);
   Hz[o]-=ch*(e4+Q[3][o]+Er[o]/(i+.5f));}
  for(int i=0;i<NR;i++)for(int k=1;k<NZ;k++){size_t o=I(i,k);
   float h1=Hp[o]-Hp[o-1],h2=Hr[o]-Hr[o-1],h3=i?Hz[o]-Hz[o-NZ-1]:2*Hz[o],h4=i?((i+.5f)*Hp[o]-(i-.5f)*Hp[o-NZ-1])/i:0;
   Q[4][o]=bze[k]*Q[4][o]+cze[k]*h1;Q[5][o]=bze[k]*Q[5][o]+cze[k]*h2;Q[6][o]=bre[i]*Q[6][o]+cre[i]*h3;Q[7][o]=bre[i]*Q[7][o]+cre[i]*h4;
   if(!M[0][o])Er[o]+=ch*(Hz[o]/(i+.5f)-h1-Q[4][o]);
   if(!M[1][o])Ep[o]+=ch*(h2+Q[5][o]-h3-Q[6][o]);
   if(i&&!M[2][o])Ez[o]+=ch*(h4+Q[7][o]-Hr[o]/i);}
  if(load)for(int i=0;i<ia;i++)for(int k=kl;k<=ke;k++){size_t o=I(i,k);float q=1/(1+la[k]);Er[o]*=q;Ep[o]*=q;Ez[o]*=q;}
  double t=n*dt,g=exp(-pow((t-t0)/tau,2))*sin(2*M_PI*f0*(t-t0));
  if(getenv("DIP")){size_t o=I(0,ks);Er[o]+=g;Ep[o]-=g;}else for(int i=0;i*dr<a;i++){size_t o=I(i,ks);double x=kc*(i+.5)*dr;if((i+.5)*dr<a)Er[o]+=g*j1(x)/x;x=kc*i*dr;if(i*dr<a)Ep[o]-=g*(i?j0(x)-j1(x)/x:.5);}
  if(n%step==0){
   for(int j=0;j<NF;j++){double complex x;x=cexp(-2*M_PI*f[j]*t*_Complex_I);double complex xh=cexp(-2*M_PI*f[j]*(t-dt/2)*_Complex_I);
    double complex*s=S+(size_t)j*4*(2*nS+nC);
    for(int b=0;b<2;b++){int k=b?kb:ka;for(int i=0;i<nS;i++,s+=4){size_t o=I(i,k);s[0]+=x*Er[o];s[1]+=x*.5*(Ep[o]+Ep[o+NZ+1]);
      s[2]+=xh*.25*(Hr[o]+Hr[o-1]+Hr[o+NZ+1]+Hr[o+NZ]);s[3]+=xh*.5*(Hp[o]+Hp[o-1]);}}
    for(int k=ka;k<kb;k++,s+=4){size_t o=I(is,k);s[0]+=x*.5*(Ep[o]+Ep[o+1]);s[1]+=x*Ez[o];s[2]+=xh*.25*(Hz[o]+Hz[o+1]+Hz[o-NZ-1]+Hz[o-NZ]);s[3]+=xh*.5*(Hp[o]+Hp[o-NZ-1]);}
   }
   double complex x=cexp(-2*M_PI*f[26]*t*_Complex_I);for(size_t o=0;o<N;o++){G[o]+=x*Er[o];G[o+N]+=x*Ep[o];G[o+2*N]+=x*Ez[o];}}
  if(n%(NT/8)==0){double e=0;for(size_t o=0;o<N;o++)e+=Er[o]*Er[o]+Ep[o]*Ep[o]+Ez[o]*Ez[o];size_t w=0;int q=0;for(int j=0;j<3;j++)for(size_t o=0;o<N;o++)if(fabsf(A[j][o])>fabsf(A[q][w])){q=j;w=o;}fprintf(stderr,"%.1f ns energy %.3g max comp %d r %.3f z %.3f val %.2g\n",t*1e9,e,q,(w/(NZ+1))*dr,z0+(w%(NZ+1))*dr,A[q][w]);}
 }
 FILE*o=fopen(v[5],"wb");double h[10]={dr,NR,NZ,z0,is,ka,kb,NF,nS,nC};fwrite(h,8,10,o);fwrite(f,8,NF,o);fwrite(S,16,(size_t)NF*4*(2*nS+nC),o);fwrite(G,16,3*N,o);for(int j=0;j<3;j++)fwrite(M[j],1,N,o);fclose(o);return 0;}
