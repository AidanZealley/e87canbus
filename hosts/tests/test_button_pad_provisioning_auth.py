"""The provisioned button-pad identity is understood by coordinator auth."""

import base64
from urllib.parse import quote

import pytest
from cryptography import x509
from cryptography.hazmat.primitives import serialization
from e87canbus.api.auth import ApplicationAuthenticator, DeviceRole, PrincipalKind
from e87ctl.button_pad_flash import _identity
from e87ctl.recovery import create_recovery_package


@pytest.mark.asyncio
async def test_generated_certificate_is_accepted_by_coordinator() -> None:
    package = create_recovery_package()
    device_id, entries = _identity(package)
    certificate = x509.load_pem_x509_certificate(base64.b64decode(entries["client_cert"][1]))
    pem = certificate.public_bytes(serialization.Encoding.PEM).decode()
    authenticator = ApplicationAuthenticator(
        installation_id=package.installation_id,
        operator_password_hash="$argon2id$test",
    )
    principal = await authenticator._authenticate(
        client_address="127.0.0.1",
        headers={
            "x-e87-client-verify": "SUCCESS",
            "x-e87-client-certificate": quote(pem),
        },
    )
    assert principal.kind is PrincipalKind.DEVICE
    assert principal.role is DeviceRole.BUTTON_PAD
    assert principal.device_id == device_id
