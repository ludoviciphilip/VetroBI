import { describe, it, expect, vi, beforeEach } from 'vitest';

// v0.12 Frente A2 (RLS): "visualizar como papel" tem que de fato chamar os
// comandos Rust (set_rls_roles/set_active_roles/set_simulated_user) --
// antes desta rodada, GovernanceView.tsx só atualizava o estado do store e
// o DaxEngine (TS), sem nenhum efeito no motor Rust do app desktop (ver
// docs/TS_ONLY_INVENTORY.md §2).
vi.mock('../../bridge/tauriBridge', async () => {
  const actual = await vi.importActual<any>('../../bridge/tauriBridge');
  return {
    ...actual,
    isTauriRuntime: vi.fn(() => true),
    setRlsRoles: vi.fn(async () => {}),
    setActiveRoles: vi.fn(async () => {}),
    setSimulatedUser: vi.fn(async () => {}),
  };
});

import { useBiStore } from '../useBiStore';
import { setRlsRoles, setActiveRoles, setSimulatedUser } from '../../bridge/tauriBridge';

describe('"visualizar como papel" (GovernanceView) liga ao motor Rust', () => {
  beforeEach(() => {
    vi.mocked(setRlsRoles).mockClear();
    vi.mocked(setActiveRoles).mockClear();
    vi.mocked(setSimulatedUser).mockClear();
    useBiStore.setState({
      activeRole: null,
      rlsRoles: [
        { id: 'role_a', name: 'Curitiba', rules: [{ tableId: 'd_Cliente', filterExpression: '[Cidade] = "Curitiba"' }] },
        { id: 'role_b', name: 'Londrina', rules: [{ tableId: 'd_Cliente', filterExpression: '[Cidade] = "Londrina"' }] },
      ],
    } as any);
  });

  it('setActiveRole(roleId) envia as definições de papel e o papel ativo ao Rust', async () => {
    useBiStore.getState().setActiveRole('role_a');

    await vi.waitFor(() => expect(setActiveRoles).toHaveBeenCalled());

    expect(useBiStore.getState().activeRole).toBe('role_a');
    const rolesSent = vi.mocked(setRlsRoles).mock.calls.at(-1)![0];
    expect(rolesSent).toEqual([
      { name: 'Curitiba', tablePermissions: [{ table: 'd_Cliente', filterExpression: '[Cidade] = "Curitiba"' }] },
      { name: 'Londrina', tablePermissions: [{ table: 'd_Cliente', filterExpression: '[Cidade] = "Londrina"' }] },
    ]);
    expect(setActiveRoles).toHaveBeenCalledWith(['role_a']);
  });

  it('setActiveRole(null) ("Admin Geral") limpa o papel ativo no Rust', async () => {
    useBiStore.getState().setActiveRole('role_a');
    await vi.waitFor(() => expect(setActiveRoles).toHaveBeenCalledWith(['role_a']));

    useBiStore.getState().setActiveRole(null);
    await vi.waitFor(() => expect(setActiveRoles).toHaveBeenCalledWith([]));

    expect(useBiStore.getState().activeRole).toBeNull();
  });

  it('setActiveUser envia USERPRINCIPALNAME() simulado ao Rust', async () => {
    useBiStore.getState().setActiveUser({
      username: 'ana',
      userPrincipalName: 'ana@contoso.com',
      userObjectId: 'obj-1',
      userCulture: 'pt-BR',
      customData: '',
    });

    await vi.waitFor(() => expect(setSimulatedUser).toHaveBeenCalledWith('ana@contoso.com'));
  });
});
