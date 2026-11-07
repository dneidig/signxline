"""Spike C: AdES basic validation (ETSI EN 319 102-1 §5.3) of the first PDF
signature via pyHanko's API, plus a structural PAdES baseline-level check.

pyHanko's CLI does not print a PAdES baseline level. The level reported here
is derived from the signature's structure against ETSI EN 319 142-1 §6.3 and
§6.2.1 (B-T adds a signature-time-stamp, B-LT adds a /DSS, B-LTA a document
time-stamp); it is computed by this script, not by pyHanko.

usage: python ades_check.py <sealed.pdf> <ca.pem>
"""
import asyncio
import sys

from pyhanko.keys import load_cert_from_pemder
from pyhanko.pdf_utils.reader import PdfFileReader
from pyhanko.sign.validation.ades import ades_basic_validation
from pyhanko.sign.validation.policy_decl import SignatureValidationSpec
from pyhanko.sign.validation.status import PdfSignatureStatus
from pyhanko_certvalidator.context import CertValidationPolicySpec
from pyhanko_certvalidator.policy_decl import CertRevTrustPolicy, NO_REVOCATION
from pyhanko_certvalidator.registry import SimpleTrustManager


async def main(pdf_path, ca_path):
    ca = load_cert_from_pemder(ca_path)
    spec = SignatureValidationSpec(
        cert_validation_policy=CertValidationPolicySpec(
            trust_manager=SimpleTrustManager.build(trust_roots=[ca]),
            revinfo_policy=CertRevTrustPolicy(NO_REVOCATION),
        ),
        key_usage_settings=PdfSignatureStatus.default_usage_constraints(None),
    )
    with open(pdf_path, 'rb') as f:
        r = PdfFileReader(f)
        sig = r.embedded_signatures[0]
        res = await ades_basic_validation(
            sig.signed_data, spec, raw_digest=sig.compute_digest()
        )
        ind = res.ades_subindic
        print(f"AdES basic validation (EN 319 102-1 5.3): {ind.status.name}/{ind.standard_name}")
        if res.failure_msg:
            print(f"  failure: {res.failure_msg}")
        print(f"  api status: intact={res.api_status.intact} valid={res.api_status.valid} trusted={res.api_status.trusted}")

        subfilter = sig.sig_object.get('/SubFilter')
        attrs = {a['type'].native for a in sig.signer_info['signed_attrs']}
        unsigned = sig.signer_info['unsigned_attrs']
        unsigned = {a['type'].native for a in unsigned} if unsigned.native else set()
        has_m = '/M' in sig.sig_object
        has_dss = '/DSS' in r.root
        doc_ts = any(s.sig_object.get('/Type') == '/DocTimeStamp' for s in r.embedded_signatures)
        checks = {
            'SubFilter /ETSI.CAdES.detached': subfilter == '/ETSI.CAdES.detached',
            'signed attr content_type': 'content_type' in attrs,
            'signed attr message_digest': 'message_digest' in attrs,
            'signed attr signing_certificate_v2': 'signing_certificate_v2' in attrs,
            'no signed attr signing_time': 'signing_time' not in attrs,
            '/M present': has_m,
        }
        for k, v in checks.items():
            print(f"  {'ok  ' if v else 'FAIL'} {k}")
        print(f"  signed attrs: {sorted(attrs)}")
        if not all(checks.values()):
            level = 'none (B-B requirements not met)'
        elif doc_ts:
            level = 'B-LTA'
        elif has_dss:
            level = 'B-LT'
        elif 'signature_time_stamp_token' in unsigned:
            level = 'B-T'
        else:
            level = 'B-B'
        print(f"PAdES baseline level (structural, EN 319 142-1 6.3): {level}")


asyncio.run(main(sys.argv[1], sys.argv[2]))
