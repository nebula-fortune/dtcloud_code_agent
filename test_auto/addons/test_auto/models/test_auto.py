# -*- coding: utf-8 -*-

from dtcloud import models, fields, api


class test_auto(models.Model):
    _name = 'test.auto'
    _description = 'test_auto'

    name = fields.Char(string='Name', required=True)
