#include <windows.h>
#include <stdio.h>
#include <string.h>
#include "../src/core/sha256.c"
#include "../src/forzamp/udp_proof.c"
#include "udp_proof_vectors.h"
void memory_copy(void *d,const void *s,size_t n) {memcpy(d,s,n);}
int memory_equal(const void *a,const void *b,size_t n) {return memcmp(a,b,n)==0;}
unsigned long long fi_launch_server_unix(void) {return 1700000000;}
unsigned long long azimuth_account_xuid_value(void) {return 2;}
int fi_launch_network_allowed(void) {return 1;}
int main(void) {
    unsigned char key[32];for(int i=0;i<32;++i)key[i]=(unsigned char)i;
    for(unsigned i=0;i<8;++i) {
        unsigned char copy[147];size_t n=vector_lengths[i];memcpy(copy,vectors[i],n);
        if(!fi_udp_verify(copy,n,key))return 10+(int)i;
        fi_udp_sign(copy,n,key);if(memcmp(copy,vectors[i],n))return 20+(int)i;
        copy[n-1]^=1;if(fi_udp_verify(copy,n,key))return 30+(int)i;
    }
    unsigned char context[89]={1},read[89];unsigned long before,after;
    memcpy(context+1,vectors[0]+8,48);context[49+4]=0x65;context[49+5]=0x53;context[49+6]=0xf1;context[49+7]=0x3c;
    memcpy(context+57,key,32);
    if(!fi_udp_context_set(context,89) || !fi_udp_context_get(read,&before) || memcmp(context,read,89))return 40;
    context[56]++;if(!fi_udp_context_set(context,89) || !fi_udp_context_get(read,&after) || before!=after)return 41;
    context[57]^=1;if(!fi_udp_context_set(context,89) || !fi_udp_context_get(read,&after) || before==after)return 42;
    context[41+7]=3;if(fi_udp_context_set(context,89) || fi_udp_context_get(read,&after))return 43;
    unsigned char random[16]={0};if(!fi_udp_random(random,16) || !up_nonzero(random,16))return 44;
    fi_udp_context_clear();if(fi_udp_context_get(read,&after))return 45;
    puts("udp_proof_test: eight independent HMAC vectors, tamper, context identity/rotation/clear and CSPRNG PASS");return 0;
}
